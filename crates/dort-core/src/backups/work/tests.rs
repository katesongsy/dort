use super::*;
use crate::{
    Manifest, adoption, backups,
    local::RepositoryRegistry,
    planner::{self, Request},
    platform::{Architecture, Platform},
    state::WriterLock,
    template_files,
};
use std::{fs, os::unix::process::ExitStatusExt, process::Command};

const CRASH: &str = "DORT_TEST_BACKUP_WORK_CRASH";
const CHILD: &str = "backups::work::tests::child_write_backup";
const TEMPLATE: &str = "templates/settings.jinja";

pub(super) fn crash_before_indexing(work: &Work) {
    let applies = match std::env::var(CRASH).as_deref() {
        Ok("journal") => matches!(work, Work::Journal { .. }),
        Ok("template") => {
            matches!(work, Work::Slot(path) if path.parent().is_some_and(|root| root.ends_with("template-edits")))
        }
        _ => false,
    };
    if applies {
        use rustix::process::{Signal, getpid, kill_process};
        kill_process(getpid(), Signal::KILL).unwrap();
        unreachable!("child must stop before indexing");
    }
}

fn host(home: PathBuf) -> HostContext {
    HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap()
}

fn adopt(host: &HostContext, id: &str) {
    let repo = host.home.join("repo");
    fs::write(host.home.join(format!(".{id}")), format!("old {id}\n")).unwrap();
    let mapping = Manifest::parse(&format!(
        "schema=1\n[[files]]\nid='{id}'\nsource='files/{id}'\ntarget='~/.{id}'\nmode='link'\n"
    ))
    .unwrap()
    .files
    .remove(0);
    let plan =
        planner::plan(planner::observe(host, &repo, &[], Request::Adopt { mapping }).unwrap());
    let lock = WriterLock::acquire(host).unwrap();
    adoption::execute(
        host,
        &lock,
        adoption::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap();
}

#[test]
fn child_write_backup() {
    let Some(action) = std::env::var_os(CRASH) else {
        return;
    };
    let host = host(
        std::env::var_os("DORT_TEST_BACKUP_WORK_HOME")
            .unwrap()
            .into(),
    );
    if action == "journal" {
        adopt(&host, "interrupted");
    } else {
        let repo = host.home.join("repo");
        let source = template_files::show(&host, &repo, Path::new(TEMPLATE)).unwrap();
        template_files::Preview::prepare(
            &host,
            &repo,
            template_files::Change::Edit(source),
            "updated template\n".into(),
        )
        .unwrap()
        .approve()
        .execute(&host)
        .unwrap();
    }
    panic!("backup indexing fault not reached");
}

fn fixture() -> (tempfile::TempDir, HostContext) {
    let temp = tempfile::tempdir().unwrap();
    let host = host(temp.path().canonicalize().unwrap());
    let repo = host.home.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join("files")).unwrap();
    fs::create_dir_all(repo.join("templates")).unwrap();
    fs::write(repo.join("dort.toml"), b"schema=1\n").unwrap();
    fs::write(repo.join(TEMPLATE), b"original template\n").unwrap();
    let lock = WriterLock::acquire(&host).unwrap();
    RepositoryRegistry::register(&host, &lock, &repo).unwrap();
    (temp, host)
}

fn manifest_copy(host: &HostContext, n: usize) -> PrivateDir {
    let path = host
        .state_dir
        .join("manifest-repairs")
        .join(format!("{n:064x}"));
    let dir = PrivateDir::open(&path, true).unwrap().unwrap();
    dir.create_backup("before.toml", b"schema=1\n").unwrap();
    dir
}

#[test]
fn killed_publishers_recover_only_the_interrupted_work() {
    for action in ["journal", "template"] {
        let (_temp, host) = fixture();
        assert!(backups::page(&host, None).unwrap().rows.is_empty());
        adopt(&host, "unrelated");
        let unrelated_journal = backups::page(&host, None).unwrap().rows[0]
            .journal()
            .unwrap()
            .clone();
        let (db, _) = crate::state_db::shared(&host, true).unwrap().unwrap();
        assert_eq!(
            db.execute(
                "DELETE FROM backups WHERE transaction_id = ?1",
                [&unrelated_journal.transaction_id]
            )
            .unwrap(),
            2
        );
        drop(db);
        let unrelated_slot = manifest_copy(&host, 1).path.join("before.toml");
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CHILD, "--nocapture"])
            .env(CRASH, action)
            .env("DORT_TEST_BACKUP_WORK_HOME", &host.home)
            .output()
            .unwrap();
        assert_eq!(
            output.status.signal(),
            Some(9),
            "{action}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let first = backups::page(&host, None).unwrap();
        assert!(!first.stale);
        assert_eq!(first.rows.len(), if action == "journal" { 2 } else { 1 });
        let index = backups::Index::open(&host).unwrap();
        assert!(
            index
                .journal_references(&unrelated_journal)
                .unwrap()
                .is_empty()
        );
        assert!(first.rows.iter().all(|row| row.source() != unrelated_slot));
        let (kind, expected, live, live_expected) = if action == "journal" {
            (
                Kind::OriginalFile,
                b"old interrupted\n".as_slice(),
                host.home.join(".interrupted"),
                b"old interrupted\n".as_slice(),
            )
        } else {
            (
                Kind::Template,
                b"original template\n".as_slice(),
                host.home.join("repo").join(TEMPLATE),
                b"updated template\n".as_slice(),
            )
        };
        assert_eq!(fs::read(live).unwrap(), live_expected);
        let row = first.rows.iter().find(|row| row.kind() == kind).unwrap();
        let reference = row.reference();
        let row = index.lookup(&reference).unwrap().unwrap();
        let target = host.home.join("verified-copy");
        let preview = backups::preview(&host, row, &target).unwrap();
        backups::copy(&host, preview.approve()).unwrap();
        assert_eq!(fs::read(target).unwrap(), expected);
        assert_eq!(
            backups::page(&host, None).unwrap().rows.len(),
            first.rows.len()
        );
        let rebuilt = backups::rebuild(&host).unwrap();
        assert!(
            rebuilt
                .rows
                .iter()
                .any(|row| row.journal() == Some(&unrelated_journal))
        );
        assert!(
            rebuilt
                .rows
                .iter()
                .any(|row| row.source() == unrelated_slot)
        );
        assert!(rebuilt.rows.iter().any(|row| row.reference() == reference));
    }
}

#[test]
fn opening_drains_only_one_batch() {
    let (_temp, host) = fixture();
    assert!(backups::page(&host, None).unwrap().rows.is_empty());
    let lock = WriterLock::acquire(&host).unwrap();
    for n in 1..=REPLAY_BATCH + 1 {
        let path = host
            .state_dir
            .join("manifest-repairs")
            .join(format!("{n:064x}"));
        Work::slot(&path).reserve(&host).unwrap();
        manifest_copy(&host, n as usize);
    }
    drop(lock);
    let page = backups::page(&host, None).unwrap();
    assert_eq!(page.rows.len(), REPLAY_BATCH as usize);
    assert!(page.stale);
    let next = backups::page(&host, None).unwrap();
    assert_eq!(next.rows.len(), REPLAY_BATCH as usize + 1);
    assert!(!next.stale);
}
