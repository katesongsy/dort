mod support;

use dort_core::{
    bootstrap::{ClonePreview, CloneResult},
    git::Git,
};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};
use support::TestHome;

struct Fixture {
    home: TestHome,
    root: PathBuf,
    executable: PathBuf,
    git: Git,
}

impl Fixture {
    fn new() -> Option<Self> {
        // Optional real-Git integration coverage; deterministic fake-backend and
        // missing-executable cases below never require an installed Git.
        let executable = [
            "/usr/bin/git",
            "/usr/local/bin/git",
            "/opt/homebrew/bin/git",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file());
        let Some(executable) = executable else {
            eprintln!("skipping real-Git fixture: Git not installed");
            return None;
        };
        let home = TestHome::new();
        let root = home.sandbox.path().canonicalize().unwrap().join("repo");
        fs::create_dir(&root).unwrap();
        let git = Git::new(executable.clone()).unwrap();
        let fixture = Self {
            home,
            root,
            executable,
            git,
        };
        fixture.command(&["init", "--initial-branch=main"]);
        Some(fixture)
    }

    fn git_command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command
            .env_clear()
            .env("HOME", &self.home.host.home)
            .env("PATH", "/no-external-programs")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C")
            .current_dir(&self.root)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ]);
        command
    }

    fn command(&self, args: &[&str]) -> Vec<u8> {
        let output = self.git_command().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "fixture Git failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn commit(&self) {
        self.command(&["add", "--all"]);
        self.command(&["commit", "-m", "fixture"]);
    }
}

// Compare identities/modes/mtime, directory layouts and file bytes, including
// index, config, refs and linked source. Ignore atime: read-only is not no-access-time.
type FileSnapshot = (PathBuf, u64, u32, i64, i64, Vec<u8>);
fn snapshot(root: &Path) -> Vec<FileSnapshot> {
    fn visit(path: &Path, result: &mut Vec<FileSnapshot>) {
        let metadata = fs::symlink_metadata(path).unwrap();
        if metadata.is_dir() {
            result.push((
                path.into(),
                metadata.ino(),
                metadata.mode(),
                metadata.mtime(),
                metadata.mtime_nsec(),
                Vec::new(),
            ));
            for entry in fs::read_dir(path).unwrap() {
                visit(&entry.unwrap().path(), result);
            }
        } else {
            let bytes = if metadata.is_symlink() {
                fs::read_link(path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes()
            } else {
                fs::read(path).unwrap()
            };
            result.push((
                path.into(),
                metadata.ino(),
                metadata.mode(),
                metadata.mtime(),
                metadata.mtime_nsec(),
                bytes,
            ));
        }
    }
    let mut result = Vec::new();
    visit(root, &mut result);
    result.sort();
    result
}

#[test]
fn unborn_dirty_staged_rename_and_unusual_paths_are_read_only() {
    let Some(f) = Fixture::new() else {
        return;
    };
    fs::write(f.root.join("space and\nnewline"), "first body\n").unwrap();
    let status = f.git.status(&f.root).unwrap();
    assert!(status.branch.iter().any(|h| h.contains("initial")));
    assert_eq!(status.entries[0].path, "space and\nnewline");
    assert!(
        f.git
            .diff(&f.root, false, false)
            .unwrap()
            .entries
            .is_empty()
    );
    f.command(&["add", "--all"]);
    assert_eq!(
        f.git.diff(&f.root, true, false).unwrap().entries[0].change,
        "A"
    );
    f.command(&["commit", "-m", "first"]);
    f.command(&["mv", "space and\nnewline", "new\tname"]);
    let rename = f.git.status(&f.root).unwrap();
    assert_eq!(
        rename.entries[0].original_path.as_deref(),
        Some("space and\nnewline")
    );
    assert_eq!(rename.entries[0].path, "new\tname");
    fs::write(f.root.join("new\tname"), "secret body\x1b[31m\n").unwrap();
    symlink(f.root.join("new\tname"), f.home.host.home.join(".live")).unwrap();
    let before = snapshot(f.home.sandbox.path());
    let summary = f.git.diff(&f.root, false, false).unwrap();
    assert!(summary.patch.is_none());
    assert!(
        !serde_json::to_string(&summary)
            .unwrap()
            .contains("secret body")
    );
    let report = f.git.diff(&f.root, false, true).unwrap();
    assert!(!format!("{report:?}").contains("secret body"));
    let patch = report.patch.unwrap();
    assert!(patch.contains("secret body\\x1b[31m"));
    assert!(!patch.contains('\x1b'));
    assert_eq!(f.git.diff(&f.root, true, false).unwrap().entries.len(), 2); // no rename detection
    f.git.status(&f.root).unwrap();
    assert_eq!(before, snapshot(f.home.sandbox.path()));
    assert_eq!(
        fs::read(f.home.host.home.join(".live")).unwrap(),
        b"secret body\x1b[31m\n"
    );
    assert!(!f.home.host.config_dir.exists());
    assert!(!f.home.host.state_dir.exists());
}

#[test]
fn configured_helpers_do_not_execute_and_filters_partial_clones_fail_closed() {
    let Some(f) = Fixture::new() else {
        return;
    };
    fs::write(f.root.join("tracked"), "first\n").unwrap();
    f.commit();
    fs::write(f.root.join("tracked"), "second\n").unwrap();
    let marker = f.root.join("EXECUTED");
    let script = f.root.join("helper");
    fs::write(
        &script,
        format!("#!/bin/sh\nprintf ran > '{}'\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let program = script.to_str().unwrap();
    f.command(&["config", "core.fsmonitor", program]);
    let hooks = f.root.join("hooks");
    fs::create_dir(&hooks).unwrap();
    fs::copy(&script, hooks.join("post-index-change")).unwrap();
    f.command(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    f.command(&["config", "diff.external", program]);
    f.command(&["config", "diff.danger.command", program]);
    f.command(&["config", "diff.danger.textconv", program]);
    fs::write(f.root.join(".gitattributes"), "tracked diff=danger\n").unwrap();
    let before = snapshot(&f.root);
    f.git.status(&f.root).unwrap();
    f.git.diff(&f.root, false, true).unwrap();
    assert_eq!(before, snapshot(&f.root));
    assert!(!marker.exists());
    for key in [
        "filter.danger.clean",
        "extensions.partialClone",
        "remote.origin.promisor",
    ] {
        f.command(&["config", key, program]);
        let before = snapshot(&f.root);
        for error in [
            f.git.status(&f.root).unwrap_err(),
            f.git.diff(&f.root, false, true).unwrap_err(),
        ] {
            let error = error.to_string();
            if key.starts_with("filter.") {
                assert!(error.contains("configured content filter"), "{error}");
                assert!(error.contains("rather than risk running it"), "{error}");
            } else {
                assert!(error.contains("fetch missing files on demand"), "{error}");
                assert!(error.contains("Choose a full clone"), "{error}");
            }
            assert!(!error.contains(program));
        }
        assert_eq!(before, snapshot(&f.root));
        assert!(!marker.exists());
        f.command(&["config", "--unset", key]);
    }
    // Included repository configuration must be inspected too.
    let included = f.root.join("included-config");
    fs::write(
        &included,
        "[filter \"included\"]\nclean = must-not-execute\n",
    )
    .unwrap();
    f.command(&["config", "include.path", included.to_str().unwrap()]);
    assert!(
        f.git
            .status(&f.root)
            .unwrap_err()
            .to_string()
            .contains("configured content filter")
    );
}

#[test]
fn review_refuses_filters_in_worktree_index_and_repository_attributes() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let dir = f.root.join("nested\npath");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("file"), "not an attributes file filter=ignored\n").unwrap();
    let attrs = f.root.join(".gitattributes");
    fs::write(
        &attrs,
        "# ignored filter=driver\n\"a filter=pattern\" text\n* -filter\n* !filter\n",
    )
    .unwrap();
    f.commit();
    fs::write(f.root.join(".gitignore"), ".gitattributes\n").unwrap();
    f.git.status(&f.root).unwrap();
    f.git.diff(&f.root, false, true).unwrap();

    let refuses_review = || {
        let before = snapshot(&f.root);
        for error in [
            f.git.status(&f.root).unwrap_err(),
            f.git.diff(&f.root, false, true).unwrap_err(),
            f.git.diff(&f.root, true, false).unwrap_err(),
            f.git
                .selected_patch(&f.root, false, "nested\npath/file", None)
                .unwrap_err(),
        ] {
            assert!(error.to_string().contains("content filter"), "{error}");
            assert!(!error.to_string().contains("PRIVATE-DRIVER"));
        }
        assert_eq!(before, snapshot(&f.root));
    };
    let nested_attrs = dir.join(".gitattributes");
    fs::write(&nested_attrs, "* filter=PRIVATE-DRIVER\n").unwrap();
    refuses_review();
    fs::remove_file(nested_attrs).unwrap();

    fs::write(&attrs, "[attr]example filter=PRIVATE-DRIVER\n").unwrap();
    f.command(&["add", ".gitattributes"]);
    fs::write(&attrs, "* text\n").unwrap();
    refuses_review();

    let staged = f.command(&["rev-parse", ":.gitattributes"]);
    f.command(&["update-index", "--force-remove", ".gitattributes"]);
    fs::remove_file(&attrs).unwrap();
    let mut index = f
        .git_command()
        .args(["update-index", "--index-info"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    let oid = std::str::from_utf8(&staged).unwrap().trim();
    writeln!(
        index.stdin.take().unwrap(),
        "100644 {oid} 2\t.gitattributes"
    )
    .unwrap();
    assert!(index.wait().unwrap().success());
    refuses_review();
    fs::write(&attrs, "* text\n").unwrap();
    f.command(&["add", ".gitattributes"]);

    let info = f.root.join(".git/info/attributes");
    fs::write(&info, "\u{feff}\"*\"filter=PRIVATE-DRIVER\n").unwrap();
    refuses_review();
    fs::remove_file(info).unwrap();

    let outside = f.root.with_file_name("outside");
    fs::rename(&dir, &outside).unwrap();
    fs::write(outside.join(".gitattributes"), "* filter=PRIVATE-DRIVER\n").unwrap();
    symlink(outside, &dir).unwrap();
    let error = f.git.status(&f.root).unwrap_err().to_string();
    assert!(
        error.contains("attributes are behind a directory symlink"),
        "{error}"
    );
}

#[test]
fn clone_checks_local_config_and_the_incoming_tree_before_checkout() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let home_file = f.home.host.home.join(".editor");
    fs::write(&home_file, "untouched\n").unwrap();
    fs::write(f.root.join("settings"), "cloned\n").unwrap();
    fs::write(
        f.root.join("dort.toml"),
        "schema=1\n[[files]]\nid='editor'\nsource='settings'\ntarget='~/.editor'\nmode='link'\n",
    )
    .unwrap();
    f.commit();
    let base = f.root.parent().unwrap();
    let clone = |name: &str| {
        ClonePreview::prepare(
            &f.home.host,
            f.root.to_str().unwrap(),
            &base.join(name),
            &f.executable,
        )
        .unwrap()
        .approve()
        .execute(&f.home.host)
    };

    f.command(&["config", "filter.danger.required", "true"]);
    let error = clone("blocked-config").unwrap_err().to_string();
    assert!(error.contains("configured content filter"), "{error}");
    assert!(!base.join("blocked-config").exists());
    f.command(&["config", "--unset", "filter.danger.required"]);
    clone("normal").unwrap();
    let normal = base.join("normal");
    assert_eq!(fs::read(normal.join("settings")).unwrap(), b"cloned\n");
    let status = f.git.status(&normal).unwrap();
    assert!(status.entries.is_empty());
    assert!(status.branch.iter().any(|line| line == "head main"));

    let dir = f.root.join("nested");
    fs::create_dir(&dir).unwrap();
    let attrs = dir.join(".gitattributes");
    fs::write(&attrs, "* filter=PRIVATE-DRIVER\n").unwrap();
    f.commit();
    fs::write(&attrs, "* text\n").unwrap();
    let before = snapshot(&f.root);
    let error = clone("blocked-tree").unwrap_err().to_string();
    assert!(error.contains("content filter"), "{error}");
    assert!(!error.contains("PRIVATE-DRIVER"));
    assert!(!base.join("blocked-tree").exists());
    let partial = fs::read_dir(base)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(".dort-clone-")
        })
        .unwrap();
    assert_eq!(fs::read_dir(partial).unwrap().count(), 1);
    assert_eq!(before, snapshot(&f.root));

    fs::remove_file(&attrs).unwrap();
    symlink("* filter=PRIVATE-DRIVER", &attrs).unwrap();
    f.commit();
    let error = clone("blocked-symlink-blob").unwrap_err().to_string();
    assert!(error.contains("content filter"), "{error}");
    assert!(!base.join("blocked-symlink-blob").exists());
    assert_eq!(fs::read(home_file).unwrap(), b"untouched\n");
}

#[test]
fn an_empty_clone_is_kept_unregistered() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let destination = f.root.with_file_name("empty");
    let result = ClonePreview::prepare(
        &f.home.host,
        f.root.to_str().unwrap(),
        &destination,
        &f.executable,
    )
    .unwrap()
    .approve()
    .execute_with_result(&f.home.host)
    .unwrap();
    assert!(
        matches!(result, CloneResult::InvalidManifest { repository, .. } if repository == destination)
    );
    assert!(destination.join(".git").is_dir());
    assert!(!f.home.host.config_dir.exists());
}

#[test]
fn exact_root_detached_head_and_conflict_metadata() {
    let Some(f) = Fixture::new() else {
        return;
    };
    fs::write(f.root.join("file"), "base\n").unwrap();
    f.commit();
    fs::create_dir(f.root.join("nested")).unwrap();
    assert!(f.git.status(&f.root.join("nested")).is_err());
    assert!(f.git.status(&f.home.host.home).is_err());
    f.command(&["checkout", "--detach"]);
    assert!(
        f.git
            .status(&f.root)
            .unwrap()
            .branch
            .iter()
            .any(|b| b.contains("detached"))
    );
    // Create an unmerged index without invoking merge machinery or external helpers.
    let output = Command::new(&f.executable)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .current_dir(&f.root)
        .args(["rev-parse", "HEAD:file"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let hash = String::from_utf8(output.stdout).unwrap();
    use std::io::Write;
    let mut child = Command::new(&f.executable)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .current_dir(&f.root)
        .args(["update-index", "--index-info"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let hash = hash.trim();
    write!(
        child.stdin.take().unwrap(),
        "0 {hash}\tfile\n100644 {hash} 1\tfile\n100644 {hash} 2\tfile\n100644 {hash} 3\tfile\n"
    )
    .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(f.git.status(&f.root).unwrap().entries[0].kind, "unmerged");
    f.git.diff(&f.root, false, false).unwrap();
}

#[test]
fn binary_patches_unborn_index_and_linked_worktrees_remain_read_only() {
    let Some(f) = Fixture::new() else {
        return;
    };
    fs::write(f.root.join("binary"), b"\0PRIVATE-BINARY-BODY\xff").unwrap();
    f.command(&["add", "--all"]);
    let patch = f.git.diff(&f.root, true, true).unwrap().patch.unwrap();
    assert!(patch.contains("Binary files"));
    assert!(!patch.contains("PRIVATE-BINARY-BODY"));
    assert!(!patch.contains("GIT binary patch"));
    f.command(&["commit", "-m", "binary"]);
    let worktree = f
        .home
        .sandbox
        .path()
        .canonicalize()
        .unwrap()
        .join("worktree");
    f.command(&["worktree", "add", "--detach", worktree.to_str().unwrap()]);
    let before = snapshot(f.home.sandbox.path());
    assert!(f.git.status(&worktree).unwrap().entries.is_empty());
    assert!(
        f.git
            .diff(&worktree, true, true)
            .unwrap()
            .entries
            .is_empty()
    );
    assert_eq!(before, snapshot(f.home.sandbox.path()));
    let bare = f.home.sandbox.path().canonicalize().unwrap().join("bare");
    f.command(&["init", "--bare", bare.to_str().unwrap()]);
    assert!(f.git.status(&bare).is_err());
    f.command(&["config", "remote.origin.promisor", "false"]);
    assert!(
        f.git
            .status(&f.root)
            .unwrap_err()
            .to_string()
            .contains("settings to fetch missing files")
    );
}

#[test]
fn missing_git_invalid_protocol_and_stderr_are_safe() {
    let h = TestHome::new();
    let root = h.sandbox.path().canonicalize().unwrap();
    assert!(Git::new(PathBuf::from("git")).is_err());
    let missing = Git::new(root.join("missing-git")).unwrap();
    assert!(
        missing
            .status(&root)
            .unwrap_err()
            .to_string()
            .contains("unavailable")
    );
    let fake = root.join("git");
    for (body, expected) in [
        (
            "printf 'PRIVATE-ERROR' >&2; exit 5",
            "Dort could not read the Git configuration",
        ),
        (
            "for arg do case \"$arg\" in config|grep) exit 1;; --show-toplevel) pwd -P; exit 0;; --git-path) printf '.git/info/attributes\\n'; exit 0;; ls-files) exit 0;; status) printf 'bad'; exit 0;; esac; done",
            "NUL protocol",
        ),
        (
            "for arg do case \"$arg\" in config|grep) exit 1;; --show-toplevel) pwd -P; exit 0;; --git-path) printf '.git/info/attributes\\n'; exit 0;; ls-files) exit 0;; status) printf 'PRIVATE-ERROR' >&2; exit 2;; esac; done",
            "Git could not read status for",
        ),
    ] {
        fs::write(&fake, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let error = Git::new(fake.clone())
            .unwrap()
            .status(&root)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("PRIVATE-ERROR"));
    }
}

#[test]
fn selected_patch_uses_literal_paths_and_the_requested_comparison() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let selected = ":(glob)name*\n.txt";
    fs::write(f.root.join(selected), "base\n").unwrap();
    fs::write(f.root.join("other"), "other base\n").unwrap();
    f.commit();
    fs::write(f.root.join(selected), "staged\n").unwrap();
    fs::write(f.root.join("other"), "unrelated staged\n").unwrap();
    f.command(&["add", "--all"]);
    fs::write(f.root.join(selected), "worktree\x1b\n").unwrap();
    fs::write(f.root.join("other"), "unrelated worktree\n").unwrap();
    let before = snapshot(&f.root);

    let staged = f.git.selected_patch(&f.root, true, selected, None).unwrap();
    assert!(staged.contains("-base\n+staged\n"));
    assert!(!staged.contains("worktree") && !staged.contains("unrelated"));
    let unstaged = f
        .git
        .selected_patch(&f.root, false, selected, None)
        .unwrap();
    assert!(unstaged.contains("-staged\n+worktree\\x1b\n"));
    assert!(!unstaged.contains("unrelated"));
    assert_eq!(snapshot(&f.root), before);
}

#[test]
fn selected_patch_excludes_descendants_of_a_deleted_file() {
    let Some(f) = Fixture::new() else {
        return;
    };
    fs::write(f.root.join("old"), "old file\n").unwrap();
    f.commit();
    fs::remove_file(f.root.join("old")).unwrap();
    fs::create_dir(f.root.join("old")).unwrap();
    fs::write(f.root.join("old/new"), "new file\n").unwrap();
    fs::write(f.root.join("old/unrelated"), "unrelated descendant\n").unwrap();
    f.command(&["add", "--all"]);

    let deleted = f.git.selected_patch(&f.root, true, "old", None).unwrap();
    assert!(deleted.contains("-old file"));
    assert!(!deleted.contains("+new file") && !deleted.contains("unrelated"));
    let renamed = f
        .git
        .selected_patch(&f.root, true, "old/new", Some("old"))
        .unwrap();
    assert!(renamed.contains("-old file") && renamed.contains("+new file"));
    assert!(!renamed.contains("unrelated"));
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_paths_fail_without_lossy_identity() {
    use std::os::unix::ffi::OsStringExt;
    let Some(f) = Fixture::new() else {
        return;
    };
    fs::write(
        f.root.join(std::ffi::OsString::from_vec(vec![b'x', 255])),
        "body",
    )
    .unwrap();
    assert!(
        f.git
            .status(&f.root)
            .unwrap_err()
            .to_string()
            .contains("non-UTF-8")
    );
}
