mod support;
use dort_core::{
    Error, Manifest,
    adoption::Event,
    batch::{self, Action, Approval, RemovalAcknowledgements, Request},
    context::HostContext,
    journal,
    local::RepositoryRegistry,
    planner::DriftPolicy,
    platform::{Architecture, Platform},
    state::WriterLock,
};
use std::{fs, os::unix::fs::symlink, path::PathBuf, process::Command};
struct Fixture {
    home: support::TestHome,
    repo: PathBuf,
    id: String,
    lock: Option<WriterLock>,
    action: Action,
    original: String,
}
fn mappings() -> Vec<dort_core::model::ManagedFile> {
    Manifest::parse("schema=1\n[[files]]\nid='a'\nsource='files/shared/a'\ntarget='~/.a'\nmode='link'\n[[files]]\nid='b'\nsource='files/shared/b'\ntarget='~/.b'\nmode='link'\n[[files]]\nid='c'\nsource='files/c'\ntarget='~/.c'\nmode='link'\n").unwrap().files
}
fn request(action: Action) -> Request {
    let ids = vec!["a".into(), "b".into()];
    match action {
        Action::Adopt => Request::Adopt(mappings().into_iter().take(2).collect()),
        Action::Apply => Request::Apply(ids),
        Action::Keep => Request::Keep(ids, DriftPolicy::Refuse),
        Action::Remove => Request::Remove(ids, DriftPolicy::Refuse),
    }
}
fn approve(host: &HostContext, repo: &std::path::Path, action: Action) -> Approval {
    let plan = batch::plan(batch::observe(host, repo, &[], request(action)).unwrap());
    if action == Action::Remove {
        Approval::from_removal_plan(
            plan,
            RemovalAcknowledgements::confirm(vec!["b".into(), "a".into()]),
        )
        .unwrap()
    } else {
        Approval::from_plan(plan).unwrap()
    }
}
impl Fixture {
    fn new(action: Action) -> Self {
        let home = support::TestHome::new();
        let repo = home.repository("repo");
        let original = if action == Action::Adopt {
            "# retain comment\nschema=1\n[[files]]\nid='preserved'\nsource='preserved'\ntarget='~/.preserved'\nmode='link'\n# retain nested table\n[files.overrides]\nlinux='preserved-linux'\n".to_owned()
        } else {
            {
                let mut manifest = Manifest::parse("schema=1").unwrap();
                manifest.files = mappings();
                toml::to_string(&manifest).unwrap()
            }
        };
        fs::write(repo.join("dort.toml"), &original).unwrap();
        if action == Action::Adopt {
            for name in ["preserved", "preserved-linux"] {
                fs::write(repo.join(name), "ordinary untouched source\n").unwrap();
            }
            fs::write(
                home.host.home.join(".preserved"),
                "ordinary untouched target\n",
            )
            .unwrap();
        }
        if action != Action::Adopt {
            fs::create_dir_all(repo.join("files/shared")).unwrap();
        }
        for name in ["a", "b", "c"] {
            let path = home.host.home.join(format!(".{name}"));
            if action == Action::Adopt || action == Action::Apply {
                fs::write(&path, format!("ordinary {name}\n")).unwrap();
            }
            if action != Action::Adopt {
                let source = if name == "c" {
                    repo.join("files/c")
                } else {
                    repo.join(format!("files/shared/{name}"))
                };
                fs::write(&source, format!("ordinary {name}\n")).unwrap();
                if matches!(action, Action::Keep | Action::Remove) {
                    symlink(source, path).unwrap();
                }
            }
        }
        let lock = WriterLock::acquire(&home.host).unwrap();
        let id = RepositoryRegistry::register(&home.host, &lock, &repo).unwrap();
        Self {
            home,
            repo,
            id,
            lock: Some(lock),
            action,
            original,
        }
    }
    fn execute(
        &self,
        callback: impl FnMut(&Event) -> dort_core::Result<()>,
    ) -> dort_core::Result<Option<String>> {
        batch::execute(
            &self.home.host,
            self.lock.as_ref().unwrap(),
            approve(&self.home.host, &self.repo, self.action),
            callback,
        )
    }
    fn tx(&self) -> String {
        journal::diagnose(&self.home.host).unwrap()[0]
            .transaction_id
            .clone()
    }
    fn undo(&self, cb: impl FnMut(&Event) -> dort_core::Result<()>) -> dort_core::Result<()> {
        batch::rollback(
            &self.home.host,
            self.lock.as_ref().unwrap(),
            &self.id,
            &self.tx(),
            cb,
        )
    }
    fn restored(&self) {
        assert_eq!(
            fs::read_to_string(self.repo.join("dort.toml")).unwrap(),
            self.original
        );
        for name in ["a", "b"] {
            let path = self.home.host.home.join(format!(".{name}"));
            if matches!(self.action, Action::Keep | Action::Remove) {
                assert!(path.is_symlink());
            } else {
                assert!(!path.is_symlink());
                assert_eq!(
                    fs::read_to_string(path).unwrap(),
                    format!("ordinary {name}\n")
                );
            }
        }
        if self.action == Action::Adopt {
            assert!(!self.repo.join("files").exists());
            for name in ["preserved", "preserved-linux"] {
                assert_eq!(
                    fs::read_to_string(self.repo.join(name)).unwrap(),
                    "ordinary untouched source\n"
                );
            }
            assert_eq!(
                fs::read_to_string(self.home.host.home.join(".preserved")).unwrap(),
                "ordinary untouched target\n"
            );
        }
        assert!(
            journal::diagnose(&self.home.host)
                .unwrap()
                .iter()
                .all(|d| !d.blocks_writes())
        );
    }
}
fn actions() -> [Action; 4] {
    [Action::Adopt, Action::Apply, Action::Keep, Action::Remove]
}
#[test]
fn batch_adoption_makes_absolute_home_targets_portable() {
    let f = Fixture::new(Action::Adopt);
    let host = &f.home.host;
    let mut selected = mappings();
    selected.truncate(2);
    selected[0].target = host.home.join(".a");
    let snapshot = batch::observe(host, &f.repo, &[], Request::Adopt(selected)).unwrap();
    let approval = Approval::from_plan(batch::plan(snapshot)).unwrap();
    batch::execute(host, f.lock.as_ref().unwrap(), approval, |_| Ok(())).unwrap();
    let edited = Manifest::parse(&fs::read_to_string(f.repo.join("dort.toml")).unwrap()).unwrap();
    assert_eq!(&edited.files[1..], &mappings()[..2]);
    f.undo(|_| Ok(())).unwrap();
    f.restored();
}

#[test]
fn batch_apply_does_not_link_template_mappings_and_rolls_back() {
    let home = support::TestHome::new();
    let repo = home.repository("repo");
    fs::write(
        repo.join("dort.toml"),
        "schema=1\n[[files]]\nid='a'\nsource='files/a'\ntarget='~/.a'\nmode='link'\n[[files]]\nid='b'\nsource='templates/b.jinja'\ntarget='~/.b'\nmode='template'\npermissions='0644'\n",
    )
    .unwrap();
    fs::create_dir_all(repo.join("files")).unwrap();
    fs::create_dir_all(repo.join("templates")).unwrap();
    fs::write(repo.join("files/a"), "ordinary a\n").unwrap();
    fs::write(repo.join("templates/b.jinja"), "ordinary b\n").unwrap();
    let lock = WriterLock::acquire(&home.host).unwrap();
    let id = RepositoryRegistry::register(&home.host, &lock, &repo).unwrap();
    let plan = batch::plan(
        batch::observe(
            &home.host,
            &repo,
            &[],
            Request::Apply(vec!["a".into(), "b".into()]),
        )
        .unwrap(),
    );
    assert!(!plan.has_blockers());
    let tid = batch::execute(
        &home.host,
        &lock,
        Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap()
    .unwrap();
    assert!(home.host.home.join(".a").is_symlink());
    assert!(!home.host.home.join(".b").exists());
    batch::rollback(&home.host, &lock, &id, &tid, |_| Ok(())).unwrap();
    assert!(fs::symlink_metadata(home.host.home.join(".a")).is_err());
    assert!(!home.host.home.join(".b").exists());
}

#[test]
fn marked_adoption_warns_for_one_file_and_keeps_rollback_available() {
    let f = Fixture::new(Action::Adopt);
    let path = f.home.host.home.join(".b");
    let contents = r#"{"apiKey":"dummy-fixture"}"#;
    fs::write(&path, contents).unwrap();
    let plan =
        batch::plan(batch::observe(&f.home.host, &f.repo, &[], request(Action::Adopt)).unwrap());
    assert!(!plan.has_blockers());
    assert!(plan.requires_plain_text_confirmation());
    assert!(plan.human().contains("as plain text"));
    assert!(!plan.human().contains("dummy-fixture"));
    assert!(Approval::from_plan(plan.clone()).is_err());
    batch::execute(
        &f.home.host,
        f.lock.as_ref().unwrap(),
        Approval::from_plain_text_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap();
    assert!(path.is_symlink());
    assert!(f.home.host.home.join(".a").is_symlink());
    f.undo(|_| Ok(())).unwrap();
    assert!(!path.is_symlink());
    assert_eq!(fs::read_to_string(path).unwrap(), contents);
    assert_eq!(
        fs::read_to_string(f.repo.join("dort.toml")).unwrap(),
        f.original
    );
}

#[test]
fn combined_batches_are_one_transaction_selected_scope_and_guarded_recovery() {
    for action in actions() {
        let f = Fixture::new(action);
        let tx = f.execute(|_| Ok(())).unwrap().unwrap();
        let history = journal::diagnose(&f.home.host).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].journal_schema, Some(4));
        assert!(!history[0].blocks_writes());
        if action == Action::Adopt {
            let text = fs::read_to_string(f.repo.join("dort.toml")).unwrap();
            assert!(text.contains("# retain nested table"));
            let manifest = Manifest::parse(&text).unwrap();
            assert_eq!(
                manifest
                    .files
                    .iter()
                    .map(|m| m.id.as_str())
                    .collect::<Vec<_>>(),
                ["preserved", "a", "b"]
            );
            assert_eq!(
                manifest.files[0].source.clone().unwrap(),
                std::path::PathBuf::from("preserved")
            );
            assert_eq!(
                manifest.files[0].overrides[&dort_core::platform::Platform::Linux],
                std::path::PathBuf::from("preserved-linux")
            );
        }
        if action == Action::Apply {
            assert!(!f.home.host.home.join(".c").is_symlink());
            assert!(
                f.execute(|_| panic!("no-op allocates nothing"))
                    .unwrap()
                    .is_none()
            );
        }
        if matches!(action, Action::Keep | Action::Remove) {
            let manifest =
                Manifest::parse(&fs::read_to_string(f.repo.join("dort.toml")).unwrap()).unwrap();
            assert_eq!(manifest.files.len(), 1);
            assert_eq!(manifest.files[0].id, "c");
        }
        let p = dort_core::recovery::preview(&f.home.host, &f.id, &tx).unwrap();
        assert_eq!(p.journal_schema, 4);
        dort_core::recovery::execute(
            &f.home.host,
            f.lock.as_ref().unwrap(),
            dort_core::recovery::Approval::from_preview(p).unwrap(),
        )
        .unwrap();
        f.restored();
    }
}
#[test]
fn adoption_append_handles_absent_empty_and_inline_files_without_reordering_declarations() {
    for original in [
        "# absent files\nschema=1\n[profiles]\navailable=['work']\n[profiles.platform]\nlinux=['work']\n",
        "# empty files\nschema=1\nfiles=[]\n",
        "# inline files\nschema=1\nfiles=[{id='preserved',source='preserved',target='~/.preserved',mode='link'}]\n",
    ] {
        let mut f = Fixture::new(Action::Adopt);
        f.original = original.into();
        fs::write(f.repo.join("dort.toml"), original).unwrap();
        let before = Manifest::parse(original).unwrap();
        // Reference the previous append format, including imported
        // table positions. Existing journal digests must still reconstruct it.
        #[derive(serde::Serialize)]
        struct Addition {
            files: Vec<dort_core::model::ManagedFile>,
        }
        let added = toml::to_string(&Addition {
            files: mappings().into_iter().take(2).collect(),
        })
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
        let mut legacy = original.parse::<toml_edit::DocumentMut>().unwrap();
        if legacy.get("files").is_none() {
            legacy["files"] = added["files"].clone();
        } else if let Some(array) = legacy["files"].as_array_mut() {
            for table in added["files"].as_array_of_tables().unwrap() {
                array.push(table.clone().into_inline_table());
            }
        } else {
            unreachable!("compatibility fixtures use absent/inline declarations");
        }
        let legacy = legacy.to_string();
        let mut expected = before.clone();
        expected.files.extend(mappings().into_iter().take(2));
        assert_eq!(
            serde_json::to_value(Manifest::parse(&legacy).unwrap()).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        f.execute(|_| Ok(())).unwrap();
        let edited = fs::read_to_string(f.repo.join("dort.toml")).unwrap();
        assert_eq!(
            edited, legacy,
            "preserve old successful edit bytes for schema-4 recovery"
        );
        let after = Manifest::parse(&edited).unwrap();
        assert_eq!(after.files.len(), before.files.len() + 2);
        for (old, new) in before.files.iter().zip(&after.files) {
            assert_eq!(
                serde_json::to_value(old).unwrap(),
                serde_json::to_value(new).unwrap()
            );
        }
        assert_eq!(
            after
                .files
                .iter()
                .rev()
                .take(2)
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["b", "a"]
        );
        f.undo(|_| Ok(())).unwrap();
        f.restored();
    }
}

fn forward_inverse_error_boundaries(action: Action, undo: bool) {
    let count = event_count(action, undo);
    for stop in 1..=count {
        let f = Fixture::new(action);
        if undo {
            f.execute(|_| Ok(())).unwrap();
        }
        let mut n = 0;
        let cb = |_: &Event| {
            n += 1;
            if n == stop {
                Err(Error::Invalid("injected stop".into()))
            } else {
                Ok(())
            }
        };
        let result = if undo {
            f.undo(cb).map(|_| None)
        } else {
            f.execute(cb)
        };
        assert!(result.is_err(), "{action:?} {undo} {stop}");
        if journal::diagnose(&f.home.host)
            .unwrap()
            .iter()
            .any(|d| d.blocks_writes())
        {
            assert!(
                RepositoryRegistry::register(&f.home.host, f.lock.as_ref().unwrap(), &f.repo)
                    .is_err()
            );
        }
        f.undo(|_| Ok(()))
            .unwrap_or_else(|e| panic!("{action:?} {undo} {stop}: {e}"));
        f.restored();
    }
}
/// Each action/mode runs in its own test process so boundary coverage can run in parallel.
macro_rules! boundary_tests {
    ($($name:ident: $action:expr, $undo:expr;)*) => {$(
        #[test]
        fn $name() {
            forward_inverse_error_boundaries($action, $undo);
        }
    )*};
}
boundary_tests! {
    forward_inverse_boundary_adopt_apply: Action::Adopt, false;
    forward_inverse_boundary_adopt_rollback: Action::Adopt, true;
    forward_inverse_boundary_apply_forward: Action::Apply, false;
    forward_inverse_boundary_apply_rollback: Action::Apply, true;
    forward_inverse_boundary_keep_forward: Action::Keep, false;
    forward_inverse_boundary_keep_rollback: Action::Keep, true;
    forward_inverse_boundary_remove_forward: Action::Remove, false;
    forward_inverse_boundary_remove_rollback: Action::Remove, true;
}
fn event_count(action: Action, undo: bool) -> usize {
    let f = Fixture::new(action);
    let mut n = 0;
    if undo {
        f.execute(|_| Ok(())).unwrap();
        f.undo(|_| {
            n += 1;
            Ok(())
        })
        .unwrap();
    } else {
        f.execute(|_| {
            n += 1;
            Ok(())
        })
        .unwrap();
    }
    n
}
#[test]
fn combined_conflicts_blocked_items_acknowledgements_and_stale_approval_fail_closed() {
    let f = Fixture::new(Action::Remove);
    let p = || {
        batch::plan(batch::observe(&f.home.host, &f.repo, &[], request(Action::Remove)).unwrap())
    };
    assert!(Approval::from_plan(p()).is_err());
    for ids in [
        vec!["a".into()],
        vec!["a".into(), "a".into()],
        vec!["a".into(), "b".into(), "c".into()],
    ] {
        assert!(Approval::from_removal_plan(p(), RemovalAcknowledgements::confirm(ids)).is_err());
    }
    let approved = approve(&f.home.host, &f.repo, Action::Remove);
    fs::write(f.repo.join("files/shared/a"), "later edit").unwrap();
    assert!(batch::execute(&f.home.host, f.lock.as_ref().unwrap(), approved, |_| Ok(())).is_err());
    assert!(journal::diagnose(&f.home.host).unwrap().is_empty());
    let f = Fixture::new(Action::Adopt);
    let mut m = mappings();
    m.truncate(2);
    m[1].source = Some(m[0].source.as_ref().unwrap().join("child"));
    assert!(batch::observe(&f.home.host, &f.repo, &[], Request::Adopt(m)).is_err());
    assert!(
        batch::observe(
            &f.home.host,
            &f.repo,
            &[],
            Request::Adopt(vec![mappings()[0].clone(), mappings()[0].clone()])
        )
        .is_err()
    );
}
#[test]
fn batch_adoption_preserves_individual_reviews_and_active_profiles() {
    let f = Fixture::new(Action::Adopt);
    let mut text = format!("{}\n[profiles]\navailable=['work']\n", f.original);
    for i in 0..64 {
        text.push_str(&format!(
            "[[files]]\nid='existing-{i}'\nsource='existing/{i}'\ntarget='~/.existing-{i}'\nmode='link'\n"
        ));
    }
    fs::write(f.repo.join("dort.toml"), text).unwrap();

    let mut selected = mappings();
    selected.truncate(2);
    selected[1].profiles = vec!["work".into()];
    selected.reverse();
    let request = Request::Adopt(selected.clone());
    assert!(batch::observe(&f.home.host, &f.repo, &[], request.clone()).is_err());

    fs::create_dir_all(f.repo.join("files/shared")).unwrap();
    fs::write(f.repo.join("files/shared/b"), "already exists\n").unwrap();
    let profiles = ["work".into()];
    let plan = batch::plan(batch::observe(&f.home.host, &f.repo, &profiles, request).unwrap());
    assert!(plan.blockers.is_empty());
    assert!(!plan.items[0].has_blockers());
    assert!(plan.items[1].has_blockers());
    for (item, mapping) in plan.items.iter().zip(selected.into_iter().rev()) {
        let single = dort_core::planner::observe(
            &f.home.host,
            &f.repo,
            &profiles,
            dort_core::planner::Request::Adopt { mapping },
        )
        .unwrap();
        assert_eq!(item.inputs.active_profiles, single.active_profiles);
        assert!(item.inputs.active_profiles.contains("work"));
        assert_eq!(item.human(), dort_core::planner::plan(single).human());
    }
    assert!(Approval::from_plan(plan).is_err());
}

#[test]
fn batch_adoption_revalidates_approved_files_manifest_and_local_configuration() {
    for changed in ["destination", "manifest", "local configuration"] {
        let f = Fixture::new(Action::Adopt);
        let approval = approve(&f.home.host, &f.repo, Action::Adopt);
        let path = match changed {
            "destination" => f.home.host.home.join(".b"),
            "manifest" => f.repo.join("dort.toml"),
            _ => f.home.host.local_config_path(),
        };
        let edited = fs::read_to_string(&path).unwrap() + "\n# later edit\n";
        fs::write(&path, &edited).unwrap();
        let error = batch::execute(&f.home.host, f.lock.as_ref().unwrap(), approval, |_| {
            panic!("a stale approval must not create a transaction")
        })
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("stale or substituted batch plan"),
            "{changed}: {error}"
        );
        assert_eq!(fs::read_to_string(path).unwrap(), edited);
        assert!(!f.home.host.home.join(".a").is_symlink());
        assert!(!f.home.host.home.join(".b").is_symlink());
        assert!(!f.repo.join("files").exists());
        assert!(journal::diagnose(&f.home.host).unwrap().is_empty());
    }
}

#[test]
fn batch_adoption_revalidates_protections_from_other_registered_repositories() {
    let f = Fixture::new(Action::Adopt);
    let other = f.home.repository("other");
    let lock = f.lock.as_ref().unwrap();
    RepositoryRegistry::register(&f.home.host, lock, &other).unwrap();
    let approval = approve(&f.home.host, &f.repo, Action::Adopt);
    fs::write(
        other.join("dort.toml"),
        "schema=1\n[[secrets]]\nid='protected'\ntarget='~/.b'\n",
    )
    .unwrap();

    let error = batch::execute(&f.home.host, lock, approval, |_| {
        panic!("new protections must prevent the transaction")
    })
    .unwrap_err();
    assert!(
        error.to_string().contains("This path is protected"),
        "{error}"
    );
    f.restored();
    assert!(journal::diagnose(&f.home.host).unwrap().is_empty());
}

#[test]
fn source_or_created_directory_edits_refuse_entire_rollback() {
    for action in actions() {
        let f = Fixture::new(action);
        f.execute(|_| Ok(())).unwrap();
        fs::write(f.repo.join("files/shared/a"), "later editor change").unwrap();
        assert!(dort_core::recovery::preview(&f.home.host, &f.id, &f.tx()).is_err());
        assert!(f.undo(|_| Ok(())).is_err());
    }
    let f = Fixture::new(Action::Adopt);
    f.execute(|_| Ok(())).unwrap();
    fs::write(
        f.repo.join("files/shared/unapproved"),
        "later directory entry",
    )
    .unwrap();
    assert!(dort_core::recovery::preview(&f.home.host, &f.id, &f.tx()).is_err());
    assert!(f.undo(|_| Ok(())).is_err());
    assert!(f.home.host.home.join(".a").is_symlink());
    assert!(f.repo.join("files/shared/unapproved").is_file());
}
#[test]
fn mixed_noop_watch_and_parent_substitution_refuse_before_inverse_or_next_mutation() {
    let f = Fixture::new(Action::Apply);
    fs::remove_file(f.home.host.home.join(".a")).unwrap();
    symlink(f.repo.join("files/shared/a"), f.home.host.home.join(".a")).unwrap();
    f.execute(|_| Ok(())).unwrap();
    // The unchanged selected mapping is still watched during whole-batch rollback.
    fs::write(f.repo.join("files/shared/a"), "later source edit").unwrap();
    assert!(dort_core::recovery::preview(&f.home.host, &f.id, &f.tx()).is_err());
    assert!(f.undo(|_| Ok(())).is_err());
    assert!(f.home.host.home.join(".b").is_symlink());

    let f = Fixture::new(Action::Adopt);
    let mut substituted = false;
    let result = f.execute(|event| {
        if !substituted && matches!(event.boundary, dort_core::adoption::Boundary::Mutation) {
            substituted = true;
            // Replace the just-created parent with a symlink. No next live mutation
            // may traverse it, and recovery must not guess which directory to edit.
            fs::rename(f.repo.join("files"), f.repo.join("retained-files")).unwrap();
            symlink(f.repo.join("retained-files"), f.repo.join("files")).unwrap();
        }
        Ok(())
    });
    assert!(substituted && result.is_err());
    assert!(!f.home.host.home.join(".a").is_symlink());
    assert!(journal::diagnose(&f.home.host).unwrap()[0].blocks_writes());
    assert!(dort_core::recovery::preview(&f.home.host, &f.id, &f.tx()).is_err());
    assert!(f.undo(|_| Ok(())).is_err());
}
#[test]
fn replacing_transaction_directory_refuses_completion_with_missing_stages() {
    let f = Fixture::new(Action::Apply);
    for name in [".a", ".b"] {
        fs::remove_file(f.home.host.home.join(name)).unwrap();
    }
    let detached = f.home.host.home.join("detached-transaction");
    let mut replacement = None;
    let result = f.execute(|event| {
        if replacement.is_none()
            && event.boundary == dort_core::adoption::Boundary::Checkpoint
            && journal::diagnose(&f.home.host)?[0].phase == Some(journal::Phase::Verifying)
        {
            use std::os::unix::fs::DirBuilderExt;
            let named = dort_core::local::repository_state_path(&f.home.host, &f.id)?
                .join("transactions")
                .join(&event.transaction_id);
            fs::rename(&named, &detached).unwrap();
            fs::DirBuilder::new().mode(0o700).create(&named).unwrap();
            replacement = Some((named, event.sequence));
        }
        Ok(())
    });
    let (replacement, sequence) = replacement.expect("replaced the folder before verification");
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
    assert!(fs::read_dir(replacement).unwrap().next().is_none());
    assert!(!detached.join(format!("{:06}.json", sequence + 1)).exists());
    assert_eq!(
        fs::read_to_string(f.repo.join("dort.toml")).unwrap(),
        f.original
    );
    for name in ["a", "b"] {
        let path = f.home.host.home.join(format!(".{name}"));
        assert_eq!(
            fs::read_link(path).unwrap(),
            f.repo.join("files/shared").join(name)
        );
    }
}
#[test]
fn batch_planning_is_pure_content_free_bounded_and_creates_no_state() {
    let home = support::TestHome::new();
    let repo = home.repository("repo");
    for name in ["a", "b"] {
        fs::write(
            home.host.home.join(format!(".{name}")),
            "PRIVATE_BODY_NEVER_IN_REPORT",
        )
        .unwrap();
    }
    let snapshot = batch::observe(&home.host, &repo, &[], request(Action::Adopt)).unwrap();
    let first = batch::plan(snapshot.clone());
    let second = batch::plan(snapshot);
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap()
    );
    assert!(!first.human().contains("PRIVATE_BODY_NEVER_IN_REPORT"));
    assert!(
        !serde_json::to_string(&first)
            .unwrap()
            .contains("PRIVATE_BODY_NEVER_IN_REPORT")
    );
    assert!(!home.host.state_dir.exists() && !home.host.config_dir.exists());
    assert!(batch::observe(&home.host, &repo, &[], Request::Adopt(vec![])).is_err());
    assert!(
        batch::observe(
            &home.host,
            &repo,
            &[],
            Request::Adopt(vec![mappings()[0].clone(); 33])
        )
        .is_err()
    );
    assert!(!home.host.state_dir.exists() && !home.host.config_dir.exists());
    let mut modified = first.clone();
    modified.items[0].files[0].effects.clear();
    assert!(Approval::from_plan(modified).is_err());
}
#[test]
fn malformed_tail_or_backup_blocks_writes_and_recovery_without_ignoring_valid_prefix() {
    for backup in [false, true] {
        let f = Fixture::new(Action::Adopt);
        f.execute(|_| Ok(())).unwrap();
        let dir = dort_core::local::repository_state_path(&f.home.host, &f.id)
            .unwrap()
            .join("transactions")
            .join(f.tx());
        if backup {
            fs::write(dir.join("backup-0000"), b"damaged").unwrap();
        } else {
            let next = journal::diagnose(&f.home.host).unwrap()[0].valid_checkpoints;
            fs::write(dir.join(format!("{next:06}.json")), b"{").unwrap();
        }
        let d = journal::diagnose(&f.home.host).unwrap();
        assert!(d[0].blocks_writes() && d[0].problem.is_some());
        assert!(dort_core::recovery::preview(&f.home.host, &f.id, &f.tx()).is_err());
        assert!(f.undo(|_| Ok(())).is_err());
        assert!(f.home.host.home.join(".a").is_symlink());
        assert!(
            RepositoryRegistry::register(&f.home.host, f.lock.as_ref().unwrap(), &f.repo).is_err()
        );
    }
}
#[test]
fn valid_checksum_chain_is_not_authorization_for_changed_batch_scope() {
    let f = Fixture::new(Action::Keep);
    f.execute(|_| Ok(())).unwrap();
    let dir = dort_core::local::repository_state_path(&f.home.host, &f.id)
        .unwrap()
        .join("transactions")
        .join(f.tx());
    let count = journal::diagnose(&f.home.host).unwrap()[0].valid_checkpoints;
    let mut previous = serde_json::Value::Null;
    use sha2::{Digest, Sha256};
    for i in 0..count {
        let path = dir.join(format!("{i:06}.json"));
        let mut envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut payload: serde_json::Value =
            serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap();
        payload["header"]["profiles"] = serde_json::json!(["base", "undeclared"]);
        payload["previous_sha256"] = previous;
        let payload = serde_json::to_string(&payload).unwrap();
        let hash = format!("{:x}", Sha256::digest(payload.as_bytes()));
        envelope["payload"] = payload.into();
        envelope["sha256"] = hash.clone().into();
        fs::write(path, serde_json::to_vec(&envelope).unwrap()).unwrap();
        previous = hash.into();
    }
    assert!(
        journal::diagnose(&f.home.host).unwrap()[0]
            .problem
            .is_none()
    );
    assert!(dort_core::recovery::preview(&f.home.host, &f.id, &f.tx()).is_err());
    assert!(f.undo(|_| Ok(())).is_err());
    assert!(f.home.host.home.join(".a").is_file() && !f.home.host.home.join(".a").is_symlink());
}
#[test]
fn child_crash_probe() {
    let Some(home) = std::env::var_os("DORT_BATCH_HOME") else {
        return;
    };
    let host = HostContext::new(
        home.into(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    let repo = PathBuf::from(std::env::var_os("DORT_BATCH_REPO").unwrap());
    let action = actions()[std::env::var("DORT_BATCH_ACTION")
        .unwrap()
        .parse::<usize>()
        .unwrap()];
    let lock = WriterLock::acquire(&host).unwrap();
    let stop = std::env::var("DORT_BATCH_STOP")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let mut n = 0;
    let cb = |_: &Event| {
        n += 1;
        if n == stop {
            std::process::exit(77);
        }
        Ok(())
    };
    if let Ok(tx) = std::env::var("DORT_BATCH_TX") {
        batch::rollback(
            &host,
            &lock,
            &std::env::var("DORT_BATCH_ID").unwrap(),
            &tx,
            cb,
        )
        .unwrap();
    } else {
        batch::execute(&host, &lock, approve(&host, &repo, action), cb).unwrap();
    }
    panic!("boundary not reached");
}
fn process_exit_boundaries(index: usize, undo: bool) {
    let action = actions()[index];
    for stop in 1..=event_count(action, undo) {
        let mut f = Fixture::new(action);
        let tx = if undo {
            f.execute(|_| Ok(())).unwrap().unwrap()
        } else {
            String::new()
        };
        drop(f.lock.take());
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "child_crash_probe", "--nocapture"])
            .env_clear()
            .env("PATH", "/no-external-programs")
            .env("HOME", &f.home.host.home)
            .env("DORT_BATCH_HOME", &f.home.host.home)
            .env("DORT_BATCH_REPO", &f.repo)
            .env("DORT_BATCH_ACTION", index.to_string())
            .env("DORT_BATCH_STOP", stop.to_string());
        if undo {
            cmd.env("DORT_BATCH_TX", tx).env("DORT_BATCH_ID", &f.id);
        }
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(77),
            "{action:?} {undo} {stop}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        f.lock = Some(WriterLock::acquire(&f.home.host).unwrap());
        f.undo(|_| Ok(()))
            .unwrap_or_else(|e| panic!("{action:?} {undo} {stop}: {e}"));
        f.restored();
    }
}
macro_rules! process_exit_tests {
    ($($name:ident: $index:expr, $undo:expr;)*) => {$(
        #[test]
        fn $name() {
            process_exit_boundaries($index, $undo);
        }
    )*};
}
process_exit_tests! {
    process_exit_boundary_adopt_forward: 0, false;
    process_exit_boundary_adopt_rollback: 0, true;
    process_exit_boundary_apply_forward: 1, false;
    process_exit_boundary_apply_rollback: 1, true;
    process_exit_boundary_keep_forward: 2, false;
    process_exit_boundary_keep_rollback: 2, true;
    process_exit_boundary_remove_forward: 3, false;
    process_exit_boundary_remove_rollback: 3, true;
}
