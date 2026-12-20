mod support;
use dort_core::{
    Manifest,
    adoption::Boundary,
    backups, batch,
    local::{RepositoryRegistry, repository_state_path},
    planner::{self, DriftPolicy, Request, UnmanageMode},
    state::WriterLock,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
};

const MANIFEST: &str = "schema = 1\n[[files]]\nid = 'editor'\nsource = 'files/editor'\ntarget = '~/.editor'\nmode = 'link'\n";
const SOURCE: &str = "ordinary editor settings\n";
const LOCAL: &str = "ordinary local edit\n";
use DriftPolicy::{KeepLocal, Refuse, Replace};
use UnmanageMode::{Keep, Remove};

struct Fixture {
    home: support::TestHome,
    repo: PathBuf,
    id: String,
    lock: WriterLock,
}
impl Fixture {
    fn new(manifest: &str) -> Self {
        let home = support::TestHome::new();
        let repo = home.repository("repo");
        fs::write(repo.join("dort.toml"), manifest).unwrap();
        fs::create_dir(repo.join("files")).unwrap();
        fs::write(repo.join("files/editor"), SOURCE).unwrap();
        fs::set_permissions(repo.join("files/editor"), fs::Permissions::from_mode(0o640)).unwrap();
        symlink(repo.join("files/editor"), home.host.home.join(".editor")).unwrap();
        let lock = WriterLock::acquire(&home.host).unwrap();
        let id = RepositoryRegistry::register(&home.host, &lock, &repo).unwrap();
        Self {
            home,
            repo,
            id,
            lock,
        }
    }
    fn target(&self) -> PathBuf {
        self.home.host.home.join(".editor")
    }
    fn source(&self) -> PathBuf {
        self.repo.join("files/editor")
    }
    fn edit_locally(&self) -> fs::Metadata {
        fs::remove_file(self.target()).unwrap();
        fs::write(self.target(), LOCAL).unwrap();
        fs::set_permissions(self.target(), fs::Permissions::from_mode(0o604)).unwrap();
        fs::metadata(self.target()).unwrap()
    }
    fn plan(&self, mode: UnmanageMode, drift: DriftPolicy) -> planner::Plan {
        planner::plan(
            planner::observe(
                &self.home.host,
                &self.repo,
                &[],
                Request::Unmanage {
                    id: "editor".into(),
                    mode,
                    drift,
                },
            )
            .unwrap(),
        )
    }
    fn approve(
        &self,
        mode: UnmanageMode,
        drift: DriftPolicy,
    ) -> dort_core::Result<batch::Approval> {
        let plan = self.plan(mode, drift);
        let combined = batch::plan(batch::Snapshot {
            action: match mode {
                Keep => batch::Action::Keep,
                Remove => batch::Action::Remove,
            },
            items: vec![plan.inputs],
            blockers: vec![],
        });
        match mode {
            Keep => batch::Approval::from_plan(combined),
            Remove => batch::Approval::from_removal_plan(
                combined,
                batch::RemovalAcknowledgements::confirm(vec!["editor".into()]),
            ),
        }
    }
    fn run(&self, mode: UnmanageMode, drift: DriftPolicy) -> String {
        let approval = self.approve(mode, drift).unwrap();
        batch::execute(&self.home.host, &self.lock, approval, |_| Ok(()))
            .unwrap()
            .unwrap()
    }
    fn rollback(&self, tx: &str) -> dort_core::Result<()> {
        batch::rollback(&self.home.host, &self.lock, &self.id, tx, |_| Ok(()))
    }
    fn ids(&self) -> Vec<String> {
        Manifest::parse(&fs::read_to_string(self.repo.join("dort.toml")).unwrap())
            .unwrap()
            .files
            .into_iter()
            .map(|m| m.id)
            .collect()
    }
    fn txdir(&self, tx: &str) -> PathBuf {
        repository_state_path(&self.home.host, &self.id)
            .unwrap()
            .join("transactions")
            .join(tx)
    }
    fn backups(&self, tx: &str) -> Vec<Vec<u8>> {
        let mut found = vec![];
        for entry in fs::read_dir(self.txdir(tx)).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("backup-") || name.starts_with("op-") {
                let meta = fs::symlink_metadata(&path).unwrap();
                found.push(if meta.is_symlink() {
                    fs::read_link(&path)
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes()
                } else if meta.is_file() {
                    fs::read(&path).unwrap()
                } else {
                    continue;
                });
            }
        }
        found
    }
}

fn is_link(path: &std::path::Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

#[test]
fn removed_source_backup_explains_it_has_no_home_file_to_compare() {
    let f = Fixture::new(MANIFEST);
    f.run(Keep, Refuse);
    let Fixture { home, lock, .. } = f;
    drop(lock);
    let backup = backups::catalog(&home.host)
        .unwrap()
        .rows
        .into_iter()
        .find(|row| row.kind() == backups::Kind::OriginalFile)
        .unwrap();
    let error = backups::review_version(&home.host, backup).err().unwrap();
    assert!(
        error
            .to_string()
            .contains("repository file that Dort removed when you unmanaged"),
        "{error}"
    );
    assert!(error.to_string().contains("Copy to new path"), "{error}");
}

#[test]
fn deleted_link_is_restored_as_a_local_copy_and_rollback_restores_the_source_first() {
    let f = Fixture::new(MANIFEST);
    fs::remove_file(f.target()).unwrap();
    let plan = f.plan(Keep, Refuse);
    assert!(!plan.has_blockers(), "{}", plan.human());
    assert!(plan.files[0].drift.is_none());
    assert!(
        plan.human()
            .contains("is missing; Unmanage recreates it as a local copy."),
        "{}",
        plan.human()
    );
    let source_inode = fs::metadata(f.source()).unwrap().ino();
    let tx = f.run(Keep, Refuse);
    let local = fs::symlink_metadata(f.target()).unwrap();
    assert!(local.is_file());
    assert_eq!(local.mode() & 0o777, 0o640);
    assert_eq!(fs::read_to_string(f.target()).unwrap(), SOURCE);
    assert!(fs::symlink_metadata(f.source()).is_err());
    assert!(f.ids().is_empty());
    assert!(f.backups(&tx).contains(&SOURCE.as_bytes().to_vec()));
    let mut order_checked = false;
    batch::rollback(&f.home.host, &f.lock, &f.id, &tx, |event| {
        if event.boundary == Boundary::Mutation && fs::symlink_metadata(f.target()).is_err() {
            assert!(f.source().is_file());
            order_checked = true;
        }
        Ok(())
    })
    .unwrap();
    assert!(order_checked);
    assert!(fs::symlink_metadata(f.target()).is_err());
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
    assert_eq!(fs::metadata(f.source()).unwrap().ino(), source_inode);
    assert_eq!(fs::metadata(f.source()).unwrap().mode() & 0o777, 0o640);
    assert_eq!(f.ids(), ["editor"]);
}

#[test]
fn delete_with_a_missing_link_leaves_it_absent_and_removes_the_unused_source() {
    let f = Fixture::new(MANIFEST);
    fs::remove_file(f.target()).unwrap();
    let plan = f.plan(Remove, Refuse);
    assert!(!plan.has_blockers(), "{}", plan.human());
    assert!(plan.human().contains("is missing; it stays absent."));
    assert!(plan.files[0].requires_removal_acknowledgement);
    let tx = f.run(Remove, Refuse);
    assert!(fs::symlink_metadata(f.target()).is_err());
    assert!(fs::symlink_metadata(f.source()).is_err());
    assert!(f.ids().is_empty());
    f.rollback(&tx).unwrap();
    assert!(fs::symlink_metadata(f.target()).is_err());
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
}

#[test]
fn changed_regular_file_asks_to_keep_the_local_copy_or_use_the_source_copy() {
    let f = Fixture::new(MANIFEST);
    f.edit_locally();
    let blocked = f.plan(Keep, Refuse);
    assert!(blocked.has_blockers());
    assert_eq!(blocked.files[0].drift_choices(), [KeepLocal, Replace]);
    let text = blocked.human();
    assert!(text.contains(&format!("Expected: a link to {}", f.source().display())));
    assert!(text.contains("Found: a regular file"), "{text}");
    assert!(text.contains("Choose Keep local copy"), "{text}");
    assert!(f.approve(Keep, Refuse).is_err());

    let before = fs::metadata(f.target()).unwrap();
    let keep = f.plan(Keep, KeepLocal);
    assert!(!keep.has_blockers(), "{}", keep.human());
    assert!(keep.human().contains("Keep the local file unchanged."));
    let tx = f.run(Keep, KeepLocal);
    let after = fs::symlink_metadata(f.target()).unwrap();
    assert_eq!(
        (after.ino(), after.mode(), after.mtime(), after.mtime_nsec()),
        (
            before.ino(),
            before.mode(),
            before.mtime(),
            before.mtime_nsec()
        )
    );
    assert_eq!(fs::read_to_string(f.target()).unwrap(), LOCAL);
    assert!(fs::symlink_metadata(f.source()).is_err());
    assert!(f.ids().is_empty());
    f.rollback(&tx).unwrap();
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
    assert_eq!(fs::metadata(f.target()).unwrap().ino(), before.ino());
    assert_eq!(f.ids(), ["editor"]);

    let tx = f.run(Keep, Replace);
    assert!(!is_link(&f.target()));
    assert_eq!(fs::read_to_string(f.target()).unwrap(), SOURCE);
    assert_eq!(fs::metadata(f.target()).unwrap().mode() & 0o777, 0o640);
    assert!(fs::symlink_metadata(f.source()).is_err());
    let backups = f.backups(&tx);
    assert!(backups.contains(&LOCAL.as_bytes().to_vec()));
    assert!(backups.contains(&SOURCE.as_bytes().to_vec()));
    f.rollback(&tx).unwrap();
    assert_eq!(fs::read_to_string(f.target()).unwrap(), LOCAL);
    assert_eq!(fs::metadata(f.target()).unwrap().ino(), before.ino());
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
}

#[test]
fn changed_regular_file_is_deleted_only_after_explicit_backup_approval() {
    let f = Fixture::new(MANIFEST);
    let before = f.edit_locally();
    let blocked = f.plan(Remove, Refuse);
    assert_eq!(blocked.files[0].drift_choices(), [Replace]);
    assert!(blocked.human().contains("Choose Back up and delete"));
    assert!(f.plan(Remove, KeepLocal).has_blockers());
    let tx = f.run(Remove, Replace);
    assert!(fs::symlink_metadata(f.target()).is_err());
    assert!(fs::symlink_metadata(f.source()).is_err());
    assert!(f.backups(&tx).contains(&LOCAL.as_bytes().to_vec()));
    f.rollback(&tx).unwrap();
    assert_eq!(fs::read_to_string(f.target()).unwrap(), LOCAL);
    assert_eq!(fs::metadata(f.target()).unwrap().ino(), before.ino());
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
}

#[test]
fn missing_source_blocks_restoration_but_not_keep_local_or_delete() {
    let f = Fixture::new(MANIFEST);
    fs::remove_file(f.source()).unwrap();
    let blocked = f.plan(Keep, Refuse);
    assert!(blocked.files[0].drift.is_none());
    assert!(
        blocked.files[0]
            .blockers
            .iter()
            .any(|b| b.contains("is missing, so Dort cannot restore a local copy")),
        "{}",
        blocked.human()
    );
    let tx = f.run(Remove, Refuse);
    assert!(fs::symlink_metadata(f.target()).is_err());
    assert!(f.ids().is_empty());
    f.rollback(&tx).unwrap();
    assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
    assert_eq!(f.ids(), ["editor"]);
    fs::remove_file(f.target()).unwrap();
    assert!(f.plan(Keep, Refuse).has_blockers());

    fs::write(f.target(), LOCAL).unwrap();
    let before = fs::metadata(f.target()).unwrap();
    let blocked = f.plan(Keep, Refuse);
    assert_eq!(blocked.files[0].drift_choices(), [KeepLocal]);
    assert!(f.plan(Keep, Replace).has_blockers());
    f.run(Keep, KeepLocal);
    assert_eq!(fs::metadata(f.target()).unwrap().ino(), before.ino());
    assert_eq!(fs::read_to_string(f.target()).unwrap(), LOCAL);
    assert!(f.ids().is_empty());
}

#[test]
fn foreign_and_broken_links_are_never_followed() {
    for broken in [false, true] {
        let f = Fixture::new(MANIFEST);
        let outside = f.home.host.home.join("outside");
        if !broken {
            fs::write(&outside, LOCAL).unwrap();
        }
        fs::remove_file(f.target()).unwrap();
        symlink(&outside, f.target()).unwrap();
        let blocked = f.plan(Keep, Refuse);
        assert_eq!(blocked.files[0].drift_choices(), [Replace]);
        let text = blocked.human();
        assert!(
            text.contains(&format!("Found: a link to {}", outside.display())),
            "{text}"
        );
        assert!(text.contains("Dort will not follow it."), "{text}");
        assert!(f.plan(Keep, KeepLocal).has_blockers());
        let tx = f.run(Keep, Replace);
        assert!(!is_link(&f.target()));
        assert_eq!(fs::read_to_string(f.target()).unwrap(), SOURCE);
        assert_eq!(
            fs::read_to_string(&outside).ok(),
            (!broken).then(|| LOCAL.into())
        );
        f.rollback(&tx).unwrap();
        assert_eq!(fs::read_link(f.target()).unwrap(), outside);

        let tx = f.run(Remove, Replace);
        assert!(fs::symlink_metadata(f.target()).is_err());
        assert_eq!(
            fs::read_to_string(&outside).ok(),
            (!broken).then(|| LOCAL.into())
        );
        f.rollback(&tx).unwrap();
        assert_eq!(fs::read_link(f.target()).unwrap(), outside);
    }
}

#[test]
fn folders_and_special_files_stay_blocked_with_a_move_aside_step() {
    for special in [false, true] {
        let f = Fixture::new(MANIFEST);
        fs::remove_file(f.target()).unwrap();
        if special {
            std::os::unix::net::UnixListener::bind(f.target()).unwrap();
        } else {
            fs::create_dir(f.target()).unwrap();
            fs::write(f.target().join("inside"), LOCAL).unwrap();
        }
        for mode in [Keep, Remove] {
            for drift in [Refuse, KeepLocal, Replace] {
                let plan = f.plan(mode, drift);
                assert!(plan.has_blockers());
                assert!(plan.files[0].drift_choices().is_empty());
                assert_eq!(plan.files[0].blockers.len(), 1, "{}", plan.human());
                assert!(
                    plan.files[0].blockers[0].contains("Move it aside, then review"),
                    "{}",
                    plan.human()
                );
                assert!(f.approve(mode, drift).is_err());
            }
        }
        let kind = fs::symlink_metadata(f.target()).unwrap().file_type();
        assert_eq!(kind.is_dir(), !special);
        assert!(f.source().is_file());
        if !special {
            assert_eq!(
                fs::read_to_string(f.target().join("inside")).unwrap(),
                LOCAL
            );
        }
    }
}

#[test]
fn sources_used_by_other_mappings_profiles_or_platforms_are_kept() {
    for other in [
        "[[files]]\nid = 'other'\nsource = 'files/editor'\ntarget = '~/.other'\nmode = 'link'\n",
        "[profiles]\navailable = ['work']\n[[files]]\nid = 'other'\nsource = 'files/editor'\ntarget = '~/.other'\nmode = 'link'\nprofiles = ['work']\n",
        "[[files]]\nid = 'other'\nsource = 'files/other'\ntarget = '~/.other'\nmode = 'link'\n[files.overrides]\nmacos = 'files/editor'\n",
        "[[files]]\nid = 'other'\nsource = 'files'\ntarget = '~/.other'\nmode = 'link'\n",
    ] {
        let f = Fixture::new(&format!("{MANIFEST}{other}"));
        for mode in [Keep, Remove] {
            let plan = f.plan(mode, Refuse);
            assert!(!plan.has_blockers(), "{}", plan.human());
            let kept = format!(
                "Keep the repository source {}: still used by other.",
                f.source().display()
            );
            assert!(plan.human().contains(&kept), "{}", plan.human());
            assert!(
                !plan.files[0]
                    .effects
                    .iter()
                    .any(|e| matches!(e, planner::Effect::RemoveSource { .. }))
            );
        }
        let source = fs::metadata(f.source()).unwrap();
        f.run(Keep, Refuse);
        assert_eq!(fs::read_to_string(f.target()).unwrap(), SOURCE);
        assert_eq!(fs::metadata(f.source()).unwrap().ino(), source.ino());
        assert_eq!(fs::metadata(f.source()).unwrap().ctime(), source.ctime());
        assert_eq!(f.ids(), ["other"]);
    }
}

const OVERRIDE: &str = "[files.overrides]\nmacos = 'files/editor-macos'\n";

fn removed_sources(plan: &planner::Plan) -> Vec<PathBuf> {
    plan.files
        .iter()
        .flat_map(|file| &file.effects)
        .filter_map(|e| match e {
            planner::Effect::RemoveSource { path } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn unused_sources_for_other_platforms_are_backed_up_removed_and_restored() {
    for mode in [Keep, Remove] {
        let f = Fixture::new(&format!("{MANIFEST}{OVERRIDE}"));
        let mac = f.repo.join("files/editor-macos");
        fs::write(&mac, "macOS editor settings\n").unwrap();
        fs::set_permissions(&mac, fs::Permissions::from_mode(0o604)).unwrap();
        let inode = fs::metadata(&mac).unwrap().ino();
        let plan = f.plan(mode, Refuse);
        assert!(!plan.has_blockers(), "{}", plan.human());
        assert_eq!(removed_sources(&plan), [f.source(), mac.clone()]);
        assert!(
            plan.files[0]
                .effects
                .iter()
                .any(|e| matches!(e, planner::Effect::Backup { path } if *path == mac))
        );
        let tx = f.run(mode, Refuse);
        assert!(fs::symlink_metadata(&mac).is_err());
        assert!(fs::symlink_metadata(f.source()).is_err());
        assert!(f.ids().is_empty());
        assert!(
            f.backups(&tx)
                .contains(&b"macOS editor settings\n".to_vec())
        );
        f.rollback(&tx).unwrap();
        assert_eq!(fs::read_to_string(&mac).unwrap(), "macOS editor settings\n");
        assert_eq!(fs::metadata(&mac).unwrap().ino(), inode);
        assert_eq!(fs::metadata(&mac).unwrap().mode() & 0o777, 0o604);
        assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
        assert_eq!(f.ids(), ["editor"]);
    }
    let f = Fixture::new(&format!("{MANIFEST}{OVERRIDE}"));
    let plan = f.plan(Keep, Refuse);
    assert!(!plan.has_blockers(), "{}", plan.human());
    assert_eq!(removed_sources(&plan), [f.source()]);
    f.run(Keep, Refuse);
    assert!(f.ids().is_empty());
}

#[test]
fn sources_still_used_or_linked_by_remaining_mappings_are_kept() {
    let mac = |f: &Fixture| f.repo.join("files/editor-macos");
    for case in ["used", "linked", "linked-other-platform"] {
        let other = match case {
            "used" => {
                "[[files]]\nid = 'other'\nsource = 'files/editor-macos'\ntarget = '~/.other'\nmode = 'link'\n"
            }
            _ => {
                "[[files]]\nid = 'other'\nsource = 'files/other'\ntarget = '~/.other'\nmode = 'link'\n"
            }
        };
        let f = Fixture::new(&format!("{MANIFEST}{OVERRIDE}{other}"));
        fs::write(mac(&f), "macOS editor settings\n").unwrap();
        fs::write(f.repo.join("files/other"), "other\n").unwrap();
        let linked = match case {
            "linked" => f.source(),
            _ => mac(&f),
        };
        if case != "used" {
            symlink(&linked, f.home.host.home.join(".other")).unwrap();
        }
        let kept = match case {
            "used" => mac(&f),
            _ => linked.clone(),
        };
        let before = fs::metadata(&kept).unwrap();
        for mode in [Keep, Remove] {
            let plan = f.plan(mode, Refuse);
            assert!(!plan.has_blockers(), "{case}: {}", plan.human());
            assert!(!removed_sources(&plan).contains(&kept), "{case}");
            let reason = match case {
                "used" => "still used by other",
                _ => "the Home path of other still links to it",
            };
            let text = format!("Keep the repository source {}: {reason}.", kept.display());
            assert!(plan.human().contains(&text), "{case}: {}", plan.human());
        }
        f.run(Keep, Refuse);
        assert_eq!(fs::read_to_string(f.target()).unwrap(), SOURCE);
        assert_eq!(fs::metadata(&kept).unwrap().ino(), before.ino());
        assert_eq!(fs::metadata(&kept).unwrap().ctime(), before.ctime());
        assert_eq!(f.ids(), ["other"]);
        if case != "used" {
            assert_eq!(
                fs::read_link(f.home.host.home.join(".other")).unwrap(),
                linked
            );
        }
    }
    let f = Fixture::new(&format!(
        "{MANIFEST}[[files]]\nid = 'other'\nsource = 'files/other'\ntarget = '~/.other'\nmode = 'link'\n"
    ));
    let approval = f.approve(Remove, Refuse).unwrap();
    symlink(f.source(), f.home.host.home.join(".other")).unwrap();
    assert!(batch::execute(&f.home.host, &f.lock, approval, |_| Ok(())).is_err());
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
    assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
    assert_eq!(f.ids(), ["editor", "other"]);
}

#[test]
fn uninspectable_remaining_destination_blocks_unused_source_removal() {
    let f = Fixture::new(&format!(
        "{MANIFEST}[[files]]\nid = 'other'\nsource = 'files/other'\ntarget = '~/.nested/.other'\nmode = 'link'\n"
    ));
    let actual = f.home.host.home.join("actual");
    fs::create_dir(&actual).unwrap();
    symlink(f.source(), actual.join(".other")).unwrap();
    symlink(&actual, f.home.host.home.join(".nested")).unwrap();
    for mode in [Keep, Remove] {
        let plan = f.plan(mode, Refuse);
        assert!(plan.has_blockers(), "{}", plan.human());
        assert!(
            plan.human()
                .contains("Could not check the destination for mapping other"),
            "{}",
            plan.human()
        );
        assert!(f.approve(mode, Refuse).is_err());
    }
    assert_eq!(fs::read_to_string(actual.join(".other")).unwrap(), SOURCE);
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
    assert_eq!(f.ids(), ["editor", "other"]);
}

#[test]
fn uninspectable_remaining_destination_does_not_block_when_sources_stay() {
    for mode in [Keep, Remove] {
        let f = Fixture::new(&format!(
            "{MANIFEST}[[files]]\nid = 'other'\nsource = 'files/editor'\ntarget = '~/.nested/.other'\nmode = 'link'\n"
        ));
        let actual = f.home.host.home.join("actual");
        fs::create_dir(&actual).unwrap();
        symlink(f.source(), actual.join(".other")).unwrap();
        symlink(&actual, f.home.host.home.join(".nested")).unwrap();
        let plan = f.plan(mode, Refuse);
        assert!(!plan.has_blockers(), "{}", plan.human());
        assert!(removed_sources(&plan).is_empty());
        let tx = f.run(mode, Refuse);
        assert_eq!(fs::read_to_string(actual.join(".other")).unwrap(), SOURCE);
        assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
        assert_eq!(f.ids(), ["other"]);
        f.rollback(&tx).unwrap();
        assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
        assert_eq!(f.ids(), ["editor", "other"]);
    }
}

#[test]
fn unsafe_sources_for_other_platforms_block_with_a_move_aside_step() {
    for kind in ["folder", "hard-link", "link", "changed"] {
        let f = Fixture::new(&format!("{MANIFEST}{OVERRIDE}"));
        let mac = f.repo.join("files/editor-macos");
        match kind {
            "folder" => fs::create_dir(&mac).unwrap(),
            "hard-link" => {
                fs::write(&mac, "macOS\n").unwrap();
                fs::hard_link(&mac, f.repo.join("alias")).unwrap();
            }
            "link" => symlink(f.source(), &mac).unwrap(),
            _ => fs::write(&mac, "macOS\n").unwrap(),
        }
        if kind == "changed" {
            let approval = f.approve(Keep, Refuse).unwrap();
            fs::write(&mac, "edited after review\n").unwrap();
            assert!(batch::execute(&f.home.host, &f.lock, approval, |_| Ok(())).is_err());
            assert_eq!(fs::read_to_string(&mac).unwrap(), "edited after review\n");
        } else {
            for mode in [Keep, Remove] {
                let plan = f.plan(mode, Refuse);
                let action = if mode == Keep { "Unmanage" } else { "Delete" };
                let step = format!("Move {} aside, then review {action} again.", mac.display());
                assert!(plan.human().contains(&step), "{kind}: {}", plan.human());
                assert!(f.approve(mode, Refuse).is_err());
            }
        }
        assert!(fs::symlink_metadata(&mac).is_ok());
        assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
        assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
        assert_eq!(f.ids(), ["editor"]);
    }
}

#[test]
fn copy_comparison_reads_only_what_the_review_observed_and_never_follows_links() {
    let fixture = Fixture::new(MANIFEST);
    let compare = |plan: &planner::Plan| {
        dort_core::discovery::drift_copies(&fixture.home.host, &fixture.repo, &plan.inputs.files[0])
            .map(|copies| (copies.local().to_owned(), copies.source().to_owned()))
    };
    let refused = |reason: &str| {
        let error = compare(&fixture.plan(Keep, Refuse)).err().unwrap();
        assert!(error.contains(reason), "{error}");
    };
    fs::remove_file(fixture.target()).unwrap();
    refused("The local file is missing");
    let outside = fixture.home.host.home.join("outside");
    fs::write(&outside, LOCAL).unwrap();
    symlink(&outside, fixture.target()).unwrap();
    refused("Dort does not follow it");
    fs::remove_file(fixture.target()).unwrap();
    fs::write(fixture.target(), LOCAL).unwrap();
    let plan = fixture.plan(Keep, Refuse);
    assert_eq!(compare(&plan).unwrap(), (LOCAL.into(), SOURCE.into()));
    assert!(!serde_json::to_string(&plan).unwrap().contains(LOCAL.trim()));
    fs::write(fixture.target(), LOCAL.to_uppercase()).unwrap();
    let error = compare(&plan).err().unwrap();
    assert!(error.starts_with("Local copy: File changed"), "{error}");

    for (local, reason) in [
        (b"binary\0bytes\n".to_vec(), "Local copy: Binary"),
        (b"bell \x07\n".to_vec(), "Local copy: Binary"),
        (vec![b'x'; 70_000], "64 KiB"),
        (
            b"-----BEGIN OPENSSH PRIVATE KEY-----\n".to_vec(),
            "Local copy: Sensitive",
        ),
    ] {
        fs::write(fixture.target(), local).unwrap();
        refused(reason);
    }
    fs::write(fixture.target(), LOCAL).unwrap();
    fs::set_permissions(fixture.target(), fs::Permissions::from_mode(0o4644)).unwrap();
    refused("Special permission bits");
    fs::set_permissions(fixture.target(), fs::Permissions::from_mode(0o644)).unwrap();
    fs::hard_link(fixture.target(), fixture.home.host.home.join("second")).unwrap();
    refused("single-link");
    fs::remove_file(fixture.home.host.home.join("second")).unwrap();
    fs::remove_file(fixture.source()).unwrap();
    refused("The repository source is missing");
}

#[test]
fn marked_mappings_sharing_one_source_remove_it_once_and_roll_back_together() {
    let f = Fixture::new(&format!(
        "{MANIFEST}[[files]]\nid = 'other'\nsource = 'files/editor'\ntarget = '~/.other'\nmode = 'link'\n"
    ));
    let other = f.home.host.home.join(".other");
    symlink(f.source(), &other).unwrap();
    for action in [batch::Action::Keep, batch::Action::Remove] {
        let ids = vec!["editor".to_owned(), "other".to_owned()];
        let request = match action {
            batch::Action::Keep => batch::Request::Keep(ids.clone(), Refuse),
            _ => batch::Request::Remove(ids.clone(), Refuse),
        };
        let plan = batch::plan(batch::observe(&f.home.host, &f.repo, &[], request).unwrap());
        let removals: std::collections::BTreeSet<_> = plan
            .items
            .iter()
            .flat_map(|p| &p.files)
            .flat_map(|file| &file.effects)
            .filter_map(|e| match e {
                planner::Effect::RemoveSource { path } => Some(path.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(removals, [f.source()].into());
        let approval = if action == batch::Action::Keep {
            batch::Approval::from_plan(plan).unwrap()
        } else {
            batch::Approval::from_removal_plan(plan, batch::RemovalAcknowledgements::confirm(ids))
                .unwrap()
        };
        let tx = batch::execute(&f.home.host, &f.lock, approval, |_| Ok(()))
            .unwrap()
            .unwrap();
        for target in [f.target(), other.clone()] {
            if action == batch::Action::Keep {
                assert_eq!(fs::read_to_string(&target).unwrap(), SOURCE);
                assert!(!is_link(&target));
            } else {
                assert!(fs::symlink_metadata(&target).is_err());
            }
        }
        assert!(fs::symlink_metadata(f.source()).is_err());
        assert!(f.ids().is_empty());
        f.rollback(&tx).unwrap();
        assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
        assert_eq!(fs::read_link(&other).unwrap(), f.source());
        assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
        assert_eq!(f.ids(), ["editor", "other"]);
    }
}

#[test]
fn reviews_bind_the_observed_destination_and_rollback_refuses_substitutions() {
    let f = Fixture::new(MANIFEST);
    let approval = f.approve(Remove, Refuse).unwrap();
    f.edit_locally();
    assert!(batch::execute(&f.home.host, &f.lock, approval, |_| Ok(())).is_err());
    assert_eq!(fs::read_to_string(f.target()).unwrap(), LOCAL);
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);
    let approval = f.approve(Keep, KeepLocal).unwrap();
    fs::write(f.target(), "later ordinary edit\n").unwrap();
    assert!(batch::execute(&f.home.host, &f.lock, approval, |_| Ok(())).is_err());
    assert_eq!(f.ids(), ["editor"]);
    assert_eq!(fs::read_to_string(f.source()).unwrap(), SOURCE);

    for substitute in ["source", "local"] {
        let f = Fixture::new(MANIFEST);
        let tx = f.run(Keep, Refuse);
        match substitute {
            "source" => fs::write(f.source(), "later repository file\n").unwrap(),
            _ => fs::write(f.target(), "later ordinary edit\n").unwrap(),
        }
        assert!(f.rollback(&tx).is_err(), "{substitute}");
        assert!(!is_link(&f.target()));
        assert!(f.ids().is_empty());
    }
}

#[test]
fn unsafe_sources_are_refused_before_any_change() {
    for unsafe_source in ["hard-link", "link"] {
        let f = Fixture::new(MANIFEST);
        match unsafe_source {
            "hard-link" => fs::hard_link(f.source(), f.repo.join("alias")).unwrap(),
            _ => {
                fs::rename(f.source(), f.repo.join("real")).unwrap();
                symlink(f.repo.join("real"), f.source()).unwrap();
            }
        }
        for mode in [Keep, Remove] {
            let plan = f.plan(mode, Refuse);
            assert!(plan.has_blockers(), "{unsafe_source}: {}", plan.human());
            assert!(f.approve(mode, Refuse).is_err());
        }
        assert!(is_link(&f.target()));
        assert_eq!(f.ids(), ["editor"]);
    }
}

#[test]
fn earlier_release_unmanage_journals_recover_with_their_original_meaning() {
    // Earlier releases recorded no drift choice or removed sources, and never removed a
    // source. A journal of that shape still rolls back when its link was the managed one.
    let shared = format!(
        "{MANIFEST}[[files]]\nid = 'other'\nsource = 'files/editor'\ntarget = '~/.other'\nmode = 'link'\n"
    );
    for (manifest, drift) in [(shared.as_str(), Refuse), (MANIFEST, KeepLocal)] {
        let f = Fixture::new(manifest);
        if drift == KeepLocal {
            f.edit_locally();
        }
        let tx = f.run(Keep, drift);
        let dir = f.txdir(&tx);
        let mut previous = serde_json::Value::Null;
        let mut index = 0;
        while let Ok(bytes) = fs::read(dir.join(format!("{index:06}.json"))) {
            let mut envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let mut payload: serde_json::Value =
                serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap();
            let header = payload["header"].as_object_mut().unwrap();
            header.remove("drift");
            header.remove("removed_sources");
            for watch in header["watches"].as_array_mut().unwrap() {
                watch.as_object_mut().unwrap().remove("sources");
            }
            payload["previous_sha256"] = previous;
            let payload = serde_json::to_string(&payload).unwrap();
            let hash = format!("{:x}", Sha256::digest(payload.as_bytes()));
            envelope["payload"] = payload.into();
            envelope["sha256"] = hash.clone().into();
            fs::write(
                dir.join(format!("{index:06}.json")),
                serde_json::to_vec(&envelope).unwrap(),
            )
            .unwrap();
            previous = hash.into();
            index += 1;
        }
        if drift == Refuse {
            dort_core::recovery::preview(&f.home.host, &f.id, &tx).unwrap();
            f.rollback(&tx).unwrap();
            assert_eq!(fs::read_link(f.target()).unwrap(), f.source());
            assert_eq!(f.ids(), ["editor", "other"]);
        } else {
            // Earlier releases never recorded a changed destination; refuse rather than guess.
            assert!(f.rollback(&tx).is_err());
            assert_eq!(fs::read_to_string(f.target()).unwrap(), LOCAL);
            assert!(f.ids().is_empty());
        }
    }
}
