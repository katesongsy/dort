use super::*;
use crate::{
    local::{LocalConfig, RepositoryRegistry},
    platform::{Architecture, Platform},
};
use rustix::io::Errno;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

const SOURCE: &str = "theme = dark\nfont = mono\n";
const MANIFEST: &str = "schema = 1\n\n[[files]]\nid = 'settings'\nmode = 'link'\nsource = 'source'\ntarget = '~/app/file'\n";

struct Fixture {
    host: HostContext,
    repo: PathBuf,
    dest: PathBuf,
}

impl Fixture {
    fn new(root: &Path) -> Self {
        let host = HostContext::new(
            root.join("home"),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        let repo = root.join("repo");
        let dest = host.home.join("app/file");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(repo.join("dort.toml"), MANIFEST).unwrap();
        {
            let lock = WriterLock::acquire(&host).unwrap();
            RepositoryRegistry::register(&host, &lock, &repo).unwrap();
        }
        fs::write(repo.join("source"), SOURCE).unwrap();
        fs::set_permissions(repo.join("source"), fs::Permissions::from_mode(0o640)).unwrap();
        symlink(repo.join("source"), &dest).unwrap();
        Self { host, repo, dest }
    }

    fn template(&self) -> PathBuf {
        self.repo.join("templates/settings.jinja")
    }

    fn source(&self) -> PathBuf {
        self.repo.join("source")
    }

    fn approve(&self) -> ConvertApproval {
        Convert::prepare(&self.host, None, "settings", &[])
            .unwrap()
            .approve()
    }

    fn manifest(&self) -> ManagedFile {
        LocalConfig::load(&self.host).unwrap();
        crate::Manifest::parse(&fs::read_to_string(self.repo.join("dort.toml")).unwrap())
            .unwrap()
            .files
            .into_iter()
            .find(|file| file.id == "settings")
            .unwrap()
    }

    fn slot(&self) -> Slot {
        Slot::new(&self.host, &self.repository_id(), "settings", &self.dest).unwrap()
    }

    fn repository_id(&self) -> String {
        LocalConfig::load(&self.host)
            .unwrap()
            .repository_id(&self.repo)
            .unwrap()
            .to_owned()
    }

    fn stop_before_cleanup(&self) {
        let outcome = self
            .approve()
            .execute_at(|at| {
                if at == Boundary::Mapping {
                    Err(Errno::IO)
                } else {
                    Ok(())
                }
            })
            .unwrap();
        assert!(matches!(outcome, ConvertOutcome::NeedsRecovery { .. }));
        let _lock = WriterLock::acquire_for_generated_recovery(&self.host).unwrap();
        let state = open_locked_state(&self.host).unwrap();
        let (mut intent, _) = load_pending(&state, &self.host).unwrap().unwrap();
        intent
            .ensure_mapping(&self.host, &intent.mapping(), &mut |_| Ok(()))
            .unwrap();
        intent.complete(ConversionStep::Mapping, &state).unwrap();
        assert!(self.source().is_file());
    }

    fn finish_steps(&self) {
        let _lock = WriterLock::acquire_for_generated_recovery(&self.host).unwrap();
        let state = open_locked_state(&self.host).unwrap();
        let (mut intent, slot) = load_pending(&state, &self.host).unwrap().unwrap();
        intent
            .run(&self.host, &state, &slot, &mut |_| Ok(()))
            .unwrap();
    }

    fn recover(&self) -> ConvertOutcome {
        let reviewed = pending_conversion(&self.host).unwrap().unwrap();
        recover_reviewed_conversion(&self.host, &reviewed)
            .unwrap()
            .unwrap()
    }

    fn assert_converted(&self) {
        self.assert_mapped();
        assert_eq!(
            fs::symlink_metadata(self.source()).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }

    fn assert_mapped(&self) {
        assert_eq!(fs::read(self.template()).unwrap(), SOURCE.as_bytes());
        assert_eq!(mode(&self.template()), 0o644);
        assert!(fs::symlink_metadata(&self.dest).unwrap().is_file());
        assert_eq!(fs::read(&self.dest).unwrap(), SOURCE.as_bytes());
        assert_eq!(mode(&self.dest), 0o640);
        let mapping = self.manifest();
        assert_eq!(mapping.mode, FileMode::Template);
        assert_eq!(
            mapping.source.as_deref(),
            Some(Path::new("templates/settings.jinja"))
        );
        assert_eq!(mapping.permissions.as_deref(), Some("0640"));
        assert_eq!(self.slot().load().unwrap().unwrap().retained, None);
        assert!(pending_conversion(&self.host).unwrap().is_none());
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

fn converted(outcome: ConvertOutcome) -> Converted {
    match outcome {
        ConvertOutcome::Converted(converted) => converted,
        other => panic!("expected a conversion, got {other:?}"),
    }
}

#[test]
fn a_reviewed_conversion_copies_exact_bytes_and_removes_the_original() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let review = Convert::prepare(&f.host, None, "settings", &[]).unwrap();
    let review = review.review();
    assert_eq!(review.before, SOURCE);
    assert_eq!(review.after, SOURCE);
    assert_eq!(review.source, f.source());
    assert_eq!(review.template, Path::new("templates/settings.jinja"));
    assert_eq!(review.folder, Some(Path::new("templates")));
    assert_eq!(review.permissions, "0640");
    assert_eq!(review.template_permissions, "0644");

    let result = converted(f.approve().execute().unwrap());
    assert_eq!(result.destination, f.dest);
    assert_eq!(result.template, f.template());
    assert!(!result.source_shared);
    assert_eq!(result.permissions, "0640");
    f.assert_converted();
}

#[test]
fn a_group_writable_source_folder_inside_the_repository_converts() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let folder = f.repo.join("files");
    let source = folder.join("source");
    fs::create_dir(&folder).unwrap();
    rustix::fs::chown(&folder, None, Some(rustix::process::getegid())).unwrap();
    fs::rename(f.source(), &source).unwrap();
    fs::write(
        f.repo.join("dort.toml"),
        MANIFEST.replace("source = 'source'", "source = 'files/source'"),
    )
    .unwrap();
    fs::remove_file(&f.dest).unwrap();
    symlink(&source, &f.dest).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o775)).unwrap();

    let result = converted(f.approve().execute().unwrap());
    assert_eq!(result.template, f.template());
    assert_eq!(
        fs::symlink_metadata(&source).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    f.assert_mapped();
}

#[test]
fn a_source_with_template_syntax_refuses_and_names_the_line() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    fs::write(f.repo.join("source"), "theme = dark\nfont = {{ name }}\n").unwrap();
    let error = Convert::prepare(&f.host, None, "settings", &[])
        .unwrap_err()
        .to_string();
    assert!(error.contains("Line 2"), "{error}");
    assert!(error.contains("{{"), "{error}");
    assert!(fs::symlink_metadata(&f.dest).unwrap().is_symlink());
    assert!(!f.repo.join("templates").exists());
}

#[test]
fn each_partial_boundary_resumes_twice_and_converges() {
    for (boundary, done) in [
        (Boundary::Folder, 0usize),
        (Boundary::TemplateFile, 0),
        (Boundary::Exchanged, 1),
        (Boundary::Mapping, 2),
        (Boundary::SourceCleanup, 3),
    ] {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new(&root.path().canonicalize().unwrap());
        let outcome = f
            .approve()
            .execute_at(|at| {
                if at == boundary {
                    Err(Errno::IO)
                } else {
                    Ok(())
                }
            })
            .unwrap();
        let ConvertOutcome::NeedsRecovery { completed, .. } = outcome else {
            panic!("{boundary:?} did not need recovery: {outcome:?}");
        };
        assert_eq!(completed, STEPS[..done], "{boundary:?}");
        assert_eq!(
            f.source().exists(),
            boundary != Boundary::SourceCleanup,
            "{boundary:?}"
        );
        let reviewed = pending_conversion(&f.host).unwrap().unwrap();
        assert_eq!(reviewed.completed, STEPS[..done], "{boundary:?}");
        converted(
            recover_reviewed_conversion(&f.host, &reviewed)
                .unwrap()
                .unwrap(),
        );
        assert!(
            recover_reviewed_conversion(&f.host, &reviewed)
                .unwrap()
                .is_none(),
            "{boundary:?} left a second recovery"
        );
        f.assert_converted();
    }
}

#[test]
fn recovery_finishes_cleanup_if_the_original_is_already_absent() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    f.stop_before_cleanup();
    fs::remove_file(f.source()).unwrap();

    assert!(!converted(f.recover()).source_shared);
    f.assert_converted();
}

#[test]
fn recovery_keeps_the_original_until_the_template_bytes_match_again() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    f.stop_before_cleanup();
    fs::write(f.template(), vec![b'x'; SOURCE.len()]).unwrap();

    let reviewed = pending_conversion(&f.host).unwrap().unwrap();
    assert!(matches!(f.recover(), ConvertOutcome::NeedsRecovery { .. }));
    assert_eq!(fs::read(f.source()).unwrap(), SOURCE.as_bytes());
    assert_eq!(pending_conversion(&f.host).unwrap(), Some(reviewed));

    fs::write(f.template(), SOURCE).unwrap();
    converted(f.recover());
    f.assert_converted();
}

#[test]
fn archive_keeps_every_effect_of_a_conflicted_conversion() {
    use crate::generated::{ArchiveEvidence, ArchiveKind, preview_archive};

    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    f.stop_before_cleanup();
    fs::write(f.template(), "edited after interruption").unwrap();
    assert!(matches!(f.recover(), ConvertOutcome::NeedsRecovery { .. }));
    let manifest = fs::read(f.repo.join("dort.toml")).unwrap();
    let preview = || {
        preview_archive(&f.host, ArchiveKind::Conversion)
            .unwrap()
            .unwrap()
    };
    let approval = || {
        let review = preview();
        let id = review.operation_id.clone();
        review.approve(&id).unwrap()
    };
    let review = preview();
    assert!(
        matches!(&review.evidence, Some(ArchiveEvidence::Conversion(location)) if location.template == f.template() && location.completed.contains(&ConversionStep::Mapping))
    );
    let pending = review.pending.clone();
    let bytes = fs::read(&pending).unwrap();
    let approved = approval();
    let lock = WriterLock::acquire_for_generated_recovery(&f.host).unwrap();
    assert!(matches!(approved.execute(&f.host), Err(Error::Locked(_))));
    assert_eq!(fs::read(&pending).unwrap(), bytes);
    drop(lock);

    let approved = approval();
    let replacement = pending.with_extension("replacement");
    fs::write(&replacement, &bytes).unwrap();
    fs::set_permissions(&replacement, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(&replacement, &pending).unwrap();
    assert!(approved.execute(&f.host).is_err());
    assert_eq!(fs::read(&pending).unwrap(), bytes);
    assert!(!review.archive.exists());

    let archive = preview().archive;
    fs::create_dir(archive.parent().unwrap()).unwrap();
    fs::set_permissions(archive.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&archive, "an earlier archive").unwrap();
    assert!(approval().execute(&f.host).is_err());
    assert_eq!(fs::read(&archive).unwrap(), b"an earlier archive");
    assert_eq!(fs::read(&pending).unwrap(), bytes);
    fs::remove_file(&archive).unwrap();

    let archived = approval().execute(&f.host).unwrap();
    assert_eq!(archived.archive, archive);
    assert_eq!(fs::read(archive).unwrap(), bytes);
    assert!(!pending.exists());
    assert_eq!(fs::read(&f.dest).unwrap(), SOURCE.as_bytes());
    assert_eq!(fs::read(f.source()).unwrap(), SOURCE.as_bytes());
    assert_eq!(
        fs::read(f.template()).unwrap(),
        b"edited after interruption"
    );
    assert_eq!(fs::read(f.repo.join("dort.toml")).unwrap(), manifest);
    assert!(WriterLock::acquire(&f.host).is_ok());
}

#[test]
fn recovery_keeps_the_original_if_any_mapping_still_references_it() {
    for (reference, case_alias) in [
        ("source = 'source'", false),
        (
            "source = 'other'\nprofiles = ['inactive']\noverrides = { macos = 'source' }",
            false,
        ),
        ("source = 'SOURCE'", true),
    ] {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new(&root.path().canonicalize().unwrap());
        if case_alias && !f.repo.join("SOURCE").exists() {
            continue;
        }
        f.stop_before_cleanup();
        let manifest = f.repo.join("dort.toml");
        let declaration = fs::read_to_string(&manifest).unwrap();
        fs::write(
            &manifest,
            format!(
                "{declaration}\n[profiles]\navailable = ['inactive']\n\n[[files]]\nid = 'extra'\nmode = 'link'\ntarget = '~/app/extra'\n{reference}\n"
            ),
        )
        .unwrap();
        let result = f.recover();
        assert!(
            matches!(
                result,
                ConvertOutcome::Converted(Converted {
                    source_shared: true,
                    ..
                })
            ),
            "{reference}: {result:?}"
        );
        assert_eq!(fs::read(f.source()).unwrap(), SOURCE.as_bytes());
        f.assert_mapped();
    }
}

#[test]
fn recovery_never_unlinks_an_edited_or_replaced_original() {
    for replace in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new(&root.path().canonicalize().unwrap());
        f.stop_before_cleanup();
        let expected = if replace {
            let replacement = f.repo.join("replacement");
            fs::write(&replacement, SOURCE).unwrap();
            fs::set_permissions(&replacement, fs::Permissions::from_mode(0o640)).unwrap();
            fs::rename(replacement, f.source()).unwrap();
            SOURCE
        } else {
            fs::write(f.source(), "edited\n").unwrap();
            "edited\n"
        };

        let reviewed = pending_conversion(&f.host).unwrap().unwrap();
        assert!(matches!(f.recover(), ConvertOutcome::NeedsRecovery { .. }));
        assert_eq!(fs::read(f.source()).unwrap(), expected.as_bytes());
        assert_eq!(pending_conversion(&f.host).unwrap(), Some(reviewed));

        let saved = f.repo.join("saved");
        fs::rename(f.source(), &saved).unwrap();
        converted(f.recover());
        f.assert_converted();
        assert_eq!(fs::read(saved).unwrap(), expected.as_bytes());
    }
}

#[test]
fn schema_two_three_step_conversion_migrates_its_old_receipt_and_removes_the_original() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    f.stop_before_cleanup();
    let state = open_locked_state(&f.host).unwrap();
    let record: serde_json::Value =
        serde_json::from_str(&state.read(PENDING).unwrap().unwrap()).unwrap();
    assert_eq!(record["schema"], 2);
    assert_eq!(
        record["completed"],
        serde_json::json!(["template_file", "destination", "mapping"])
    );
    f.slot()
        .replace(DeploymentRecord {
            deployed: Stamp::new(SOURCE.as_bytes(), Mode(0o640)),
            retained: Some(f.source()),
            recreation: None,
        })
        .unwrap();

    converted(f.recover());
    f.assert_converted();
}

#[test]
fn recovery_refuses_completed_effects_that_changed_before_the_mapping_write() {
    for changed in [
        "missing destination",
        "template bytes",
        "template mode",
        "template type",
        "destination mode",
        "destination bytes",
        "destination type",
        "receipt stamp",
        "receipt source",
        "receipt recreation",
    ] {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new(&root.path().canonicalize().unwrap());
        let stopped = f
            .approve()
            .execute_at(|at| {
                if at == Boundary::Mapping {
                    Err(Errno::IO)
                } else {
                    Ok(())
                }
            })
            .unwrap();
        let ConvertOutcome::NeedsRecovery { completed, .. } = stopped else {
            panic!("expected interrupted conversion before testing {changed}");
        };
        assert_eq!(
            completed,
            [ConversionStep::TemplateFile, ConversionStep::Destination]
        );
        match changed {
            "missing destination" => fs::remove_file(&f.dest).unwrap(),
            "template bytes" => fs::write(f.template(), "edited\n").unwrap(),
            "template mode" => {
                fs::set_permissions(f.template(), fs::Permissions::from_mode(0o600)).unwrap()
            }
            "template type" => {
                fs::remove_file(f.template()).unwrap();
                symlink(f.repo.join("source"), f.template()).unwrap();
            }
            "destination mode" => {
                fs::set_permissions(&f.dest, fs::Permissions::from_mode(0o644)).unwrap()
            }
            "destination bytes" => fs::write(&f.dest, "edited\n").unwrap(),
            "destination type" => {
                fs::remove_file(&f.dest).unwrap();
                symlink(f.repo.join("source"), &f.dest).unwrap();
            }
            "receipt stamp" | "receipt source" | "receipt recreation" => {
                let mut receipt = f.slot().load().unwrap().unwrap();
                match changed {
                    "receipt stamp" => {
                        receipt.deployed = Stamp::new(b"other bytes", Mode(0o640));
                        receipt.retained = Some(f.source());
                    }
                    "receipt source" => receipt.retained = Some(f.repo.join("other")),
                    _ => receipt.recreation = Some(adoption::transaction_id()),
                }
                f.slot().replace(receipt).unwrap();
            }
            _ => unreachable!(),
        }
        let before = pending_conversion(&f.host).unwrap().unwrap();
        let outcome = recover_reviewed_conversion(&f.host, &before)
            .unwrap()
            .unwrap();
        assert!(
            matches!(outcome, ConvertOutcome::NeedsRecovery { .. }),
            "{changed}: {outcome:?}"
        );
        assert_eq!(f.manifest().mode, FileMode::Link, "{changed}");
        assert_eq!(
            pending_conversion(&f.host).unwrap(),
            Some(before),
            "{changed}"
        );
    }
}

#[test]
fn normal_write_gates_refuse_an_interrupted_conversion() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let stopped = f.approve().execute_at(|_| Err(Errno::IO)).unwrap();
    assert!(matches!(stopped, ConvertOutcome::NeedsRecovery { .. }));
    let lock = WriterLock::acquire(&f.host);
    let journal = journal::ensure_writable(&f.host);
    assert!(
        lock.is_err() && journal.is_err(),
        "lock blocked: {}; journal blocked: {}",
        lock.is_err(),
        journal.is_err()
    );
}

#[test]
fn malformed_conversion_blocks_writes_without_removing_the_record() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let state = open_locked_state(&f.host).unwrap();
    state.replace(PENDING, "{}").unwrap();
    assert!(pending_conversion(&f.host).is_err());
    assert!(WriterLock::acquire(&f.host).is_err());
    assert!(journal::ensure_writable(&f.host).is_err());
    assert_eq!(state.read(PENDING).unwrap().as_deref(), Some("{}"));
}

#[test]
fn recovery_rejects_a_recorded_source_outside_the_repository() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    f.stop_before_cleanup();
    let state = open_locked_state(&f.host).unwrap();
    let mut record: serde_json::Value =
        serde_json::from_str(&state.read(PENDING).unwrap().unwrap()).unwrap();
    record["source"]["path"] = serde_json::json!(root.path().join("outside"));
    state.replace(PENDING, &record.to_string()).unwrap();

    assert!(pending_conversion(&f.host).is_err());
    assert_eq!(fs::read(f.source()).unwrap(), SOURCE.as_bytes());
}

#[test]
fn otherwise_identical_intents_require_distinct_recovery_reviews() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let state = open_locked_state(&f.host).unwrap();
    fs::create_dir(f.repo.join("templates")).unwrap();
    let interrupt = || {
        let outcome = f
            .approve()
            .execute_at(|at| {
                if at == Boundary::TemplateFile {
                    Err(Errno::IO)
                } else {
                    Ok(())
                }
            })
            .unwrap();
        assert!(matches!(outcome, ConvertOutcome::NeedsRecovery { .. }));
        let location = pending_conversion(&f.host).unwrap().unwrap();
        let mut record: serde_json::Value =
            serde_json::from_str(&state.read(PENDING).unwrap().unwrap()).unwrap();
        let id = record
            .as_object_mut()
            .unwrap()
            .remove("transaction")
            .unwrap();
        (location, record, id)
    };
    let (first_review, first_record, first_id) = interrupt();
    clear_pending(&state).unwrap();
    fs::remove_file(f.template()).unwrap();
    let (second_review, second_record, second_id) = interrupt();
    assert_eq!(first_record, second_record);
    assert_ne!(first_id, second_id);
    assert!(matches!(
        recover_reviewed_conversion(&f.host, &first_review),
        Err(Error::Invalid(_))
    ));
    assert_eq!(pending_conversion(&f.host).unwrap(), Some(second_review));
    assert!(fs::symlink_metadata(&f.dest).unwrap().is_symlink());
    assert_eq!(f.manifest().mode, FileMode::Link);
}

#[test]
fn schema_one_conversion_can_still_be_reviewed_and_resumed() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let stopped = f
        .approve()
        .execute_at(|at| {
            if at == Boundary::Exchanged {
                Err(Errno::IO)
            } else {
                Ok(())
            }
        })
        .unwrap();
    assert!(matches!(stopped, ConvertOutcome::NeedsRecovery { .. }));
    let state = open_locked_state(&f.host).unwrap();
    let mut record: serde_json::Value =
        serde_json::from_str(&state.read(PENDING).unwrap().unwrap()).unwrap();
    record["schema"] = 1.into();
    record
        .as_object_mut()
        .unwrap()
        .remove("transaction")
        .unwrap();
    state.replace(PENDING, &record.to_string()).unwrap();

    let reviewed = pending_conversion(&f.host).unwrap().unwrap();
    assert_eq!(reviewed.completed, [ConversionStep::TemplateFile]);
    converted(
        recover_reviewed_conversion(&f.host, &reviewed)
            .unwrap()
            .unwrap(),
    );
    f.assert_converted();
}

#[test]
fn recovery_keeps_a_terminal_record_if_a_completed_effect_changes() {
    for change in ["missing template", "restored link mapping", "old receipt"] {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new(&root.path().canonicalize().unwrap());
        let stopped = f.approve().execute_at(|_| Err(Errno::IO)).unwrap();
        assert!(matches!(stopped, ConvertOutcome::NeedsRecovery { .. }));
        f.finish_steps();
        let reviewed = pending_conversion(&f.host).unwrap().unwrap();
        assert_eq!(reviewed.completed, STEPS);
        let manifest = f.repo.join("dort.toml");
        match change {
            "missing template" => fs::remove_file(f.template()).unwrap(),
            "restored link mapping" => fs::write(&manifest, MANIFEST).unwrap(),
            _ => {
                let mut receipt = f.slot().load().unwrap().unwrap();
                receipt.retained = Some(f.source());
                f.slot().replace(receipt).unwrap();
            }
        }
        let before = fs::read(&manifest).unwrap();
        let outcome = recover_reviewed_conversion(&f.host, &reviewed)
            .unwrap()
            .unwrap();
        assert!(
            matches!(outcome, ConvertOutcome::NeedsRecovery { .. }),
            "{change}: {outcome:?}"
        );
        assert_eq!(fs::read(&manifest).unwrap(), before);
        assert_eq!(pending_conversion(&f.host).unwrap(), Some(reviewed));
    }
}

#[test]
fn recovery_does_not_repeat_recorded_source_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    f.stop_before_cleanup();
    f.finish_steps();
    fs::write(f.source(), "new file\n").unwrap();

    converted(f.recover());
    assert_eq!(fs::read(f.source()).unwrap(), b"new file\n");
    f.assert_mapped();
}

#[test]
fn a_changed_source_refuses_the_stale_approval_and_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let approval = f.approve();
    fs::write(f.repo.join("source"), "theme = light\n").unwrap();
    let error = approval.execute().unwrap_err().to_string();
    assert!(error.contains("review changed"), "{error}");
    assert!(fs::symlink_metadata(&f.dest).unwrap().is_symlink());
    assert!(!f.repo.join("templates").exists());
    assert_eq!(f.manifest().mode, FileMode::Link);
    assert!(pending_conversion(&f.host).unwrap().is_none());
}

#[test]
fn a_foreign_or_unsafe_link_refuses() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    let other = f.repo.join("other");
    fs::write(&other, "elsewhere\n").unwrap();
    fs::remove_file(&f.dest).unwrap();
    symlink(&other, &f.dest).unwrap();
    let error = Convert::prepare(&f.host, None, "settings", &[])
        .unwrap_err()
        .to_string();
    assert!(error.contains("points somewhere else"), "{error}");

    fs::remove_file(&f.dest).unwrap();
    fs::write(&f.dest, "unmanaged\n").unwrap();
    let error = Convert::prepare(&f.host, None, "settings", &[])
        .unwrap_err()
        .to_string();
    assert!(error.contains("is not the managed symlink"), "{error}");
}

#[test]
fn a_source_with_a_reserved_path_spelling_refuses() {
    for name in ["RECIPIENTS.TOML", ".GiT/example"] {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new(&root.path().canonicalize().unwrap());
        let source = f.repo.join(name);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::rename(f.source(), &source).unwrap();
        fs::remove_file(&f.dest).unwrap();
        symlink(&source, &f.dest).unwrap();
        fs::write(
            f.repo.join("dort.toml"),
            MANIFEST.replace("source = 'source'", &format!("source = '{name}'")),
        )
        .unwrap();

        assert!(
            Convert::prepare(&f.host, None, "settings", &[]).is_err(),
            "{name}"
        );
        assert_eq!(fs::read(&source).unwrap(), SOURCE.as_bytes());
    }
}

#[test]
fn a_template_path_used_by_another_mapping_refuses() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    fs::create_dir_all(f.repo.join("templates")).unwrap();
    fs::write(f.repo.join("templates/settings.jinja"), "shared\n").unwrap();
    fs::write(
        f.repo.join("dort.toml"),
        format!(
            "{MANIFEST}\n[[files]]\nid = 'other'\nmode = 'template'\nsource = 'templates/settings.jinja'\ntarget = '~/app/other'\n"
        ),
    )
    .unwrap();
    let error = Convert::prepare(&f.host, None, "settings", &[])
        .unwrap_err()
        .to_string();
    assert!(error.contains("already used by another mapping"), "{error}");
}

#[test]
fn a_conversion_keeps_every_other_mapping() {
    let root = tempfile::tempdir().unwrap();
    let f = Fixture::new(&root.path().canonicalize().unwrap());
    fs::write(f.repo.join("other"), "other\n").unwrap();
    fs::write(
        f.repo.join("dort.toml"),
        format!("{MANIFEST}\n[[files]]\nid = 'extra'\nmode = 'link'\nsource = 'other'\ntarget = '~/app/extra'\n"),
    )
    .unwrap();
    converted(f.approve().execute().unwrap());
    f.assert_converted();
    let manifest =
        crate::Manifest::parse(&fs::read_to_string(f.repo.join("dort.toml")).unwrap()).unwrap();
    assert_eq!(manifest.files.len(), 2);
    assert_eq!(manifest.files[1].id, "extra");
    assert_eq!(manifest.files[1].mode, FileMode::Link);
    assert_eq!(
        manifest.files[1].source.as_deref(),
        Some(Path::new("other"))
    );
}
