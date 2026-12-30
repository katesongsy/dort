use super::inspection_defaults::{Inputs, edit_provider};
use dort_core::{
    context::HostContext,
    platform::{Architecture, Platform},
    tools::inspection::Query,
};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    host: HostContext,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        Self {
            _temp: temp,
            root,
            host,
        }
    }
    fn program(&self, relative: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "#!/bin/sh\nprintf ran > \"$HOME/calls\"\nexit 99\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
    fn manifest(&self, tools: &str) -> PathBuf {
        let path = self.root.join("dort.toml");
        fs::write(&path, format!("schema = 1\n{tools}")).unwrap();
        path
    }
}
#[test]
fn named_tool_settings_are_process_free_and_reject_conflicts_or_internal_inputs() {
    let f = Fixture::new();
    let first = f.program("bin/brew");
    let second = f.program("other/brew");
    let manifest=f.manifest("[[tools]]\nid='a'\n[tools.install]\nprovider='brew'\npackage='a'\n[[tools]]\nid='b'\n[tools.install]\nprovider='brew'\npackage='b'\n");
    let input = Inputs {
        search_dirs: vec![f.root.join("bin")],
        ..Default::default()
    };
    let chosen = input
        .clone()
        .with_settings(
            &f.host,
            &manifest,
            &[format!("a={}", second.display())],
            &[],
            &[],
        )
        .unwrap();
    assert_eq!(chosen.overrides.len(), 1);
    assert_eq!(chosen.overrides[0].executable, second);
    for values in [
        vec!["a=relative".into()],
        vec!["PRIVATE_BAD_INPUT".into()],
        vec![
            format!("a={}", first.display()),
            format!("a={}", first.display()),
        ],
        vec![
            format!("a={}", first.display()),
            format!("b={}", second.display()),
        ],
    ] {
        let error = input
            .clone()
            .with_settings(&f.host, &manifest, &values, &[], &[])
            .err()
            .unwrap()
            .to_string();
        assert!(!error.contains("PRIVATE_BAD_INPUT"));
    }
    assert!(
        input
            .with_settings(
                &f.host,
                &manifest,
                &[],
                &[format!("a={}", first.display())],
                &[]
            )
            .is_err()
    );
    assert!(!f.host.home.join("calls").exists());
}
#[test]
fn only_absolute_executable_metadata_and_path_precedence_are_used() {
    let f = Fixture::new();
    let first = f.program("first/brew");
    f.program("second/brew");
    f.program("first/node");
    fs::write(f.root.join("first/npm"), "not executable").unwrap();
    let defaults = Inputs {
        search_dirs: vec![
            PathBuf::new(),
            "relative".into(),
            f.root.join("first"),
            f.root.join("first"),
            f.root.join("second"),
        ],
        ..Default::default()
    }
    .detect(&f.host, None);
    assert_eq!(defaults.choices.len(), 2);
    assert_eq!(
        defaults.choices[0].request.as_ref().unwrap().executable,
        first
    );
    assert_eq!(
        defaults.choices[0]
            .request
            .as_ref()
            .unwrap()
            .search_dirs
            .len(),
        2
    );
    let ready = |i: usize| {
        defaults.choices[i]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .is_ok()
    };
    assert!(ready(0));
    assert!(!ready(1));
    assert!(!f.host.home.join("calls").exists());
}
#[test]
fn npm_needs_a_complete_colocated_layout_not_a_declared_runtime() {
    let f = Fixture::new();
    let node = f.program("runtime/bin/node");
    f.program("other/bin/npm"); // A launcher is never enough and is never run.
    let inputs = Inputs {
        search_dirs: vec![
            node.parent().unwrap().to_path_buf(),
            f.root.join("other/bin"),
        ],
        ..Default::default()
    };
    let manifest = f.manifest(
        "[[tools]]\nid='node-runtime'\n[tools.install]\nprovider='brew'\npackage='node'\n[[tools]]\nid='cli'\n[tools.install]\nprovider='npm'\npackage='cli'\nversion='1.2.3'\nruntime_tool='node-runtime'\n",
    );
    let incomplete = inputs.clone().detect(&f.host, Some(manifest.clone()));
    assert!(
        incomplete.choices[1]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .is_err()
    );
    assert_eq!(
        incomplete.choices[1]
            .request
            .as_ref()
            .unwrap()
            .runtime_tool
            .as_deref(),
        None
    );
    let cli = f.root.join("runtime/lib/node_modules/npm/bin/npm-cli.js");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, "DO NOT EXECUTE").unwrap();
    let complete = inputs.clone().detect(&f.host, Some(manifest));
    let request = complete.choices[1].request.as_ref().unwrap();
    assert_eq!(request.prefix.as_ref().unwrap(), &f.root.join("runtime"));
    assert_eq!(request.npm_cli.as_ref().unwrap(), &cli);
    assert!(
        complete.choices[1]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .is_ok()
    );
    let independent = f.manifest(
        "[[tools]]\nid='cli'\n[tools.install]\nprovider='npm'\npackage='cli'\nversion='1.2.3'\n",
    );
    assert!(
        inputs.clone().detect(&f.host, Some(independent)).choices[1]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .is_ok()
    );
    assert!(
        inputs.clone().detect(&f.host, None).choices[1]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .is_ok()
    );
    let second = f.program("other/bin/node");
    let other_cli = f.root.join("other/lib/node_modules/npm/bin/npm-cli.js");
    fs::create_dir_all(other_cli.parent().unwrap()).unwrap();
    fs::write(&other_cli, "DO NOT EXECUTE").unwrap();
    assert!(second.exists());
    let candidates = inputs.npm_candidates(&f.host, None);
    assert_eq!(candidates.len(), 2);
    assert!(
        inputs.detect(&f.host, None).choices[1]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .is_err()
    );
    assert!(!f.host.home.join("calls").exists());
}

#[test]
fn symlinked_homebrew_node_uses_the_path_entry_prefix_for_npm() {
    let f = Fixture::new();
    let node = f.program("homebrew/Cellar/node/1.2.3/bin/node");
    fs::create_dir_all(f.root.join("homebrew/bin")).unwrap();
    std::os::unix::fs::symlink(&node, f.root.join("homebrew/bin/node")).unwrap();
    let cli = f.root.join("homebrew/lib/node_modules/npm/bin/npm-cli.js");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, "DO NOT EXECUTE").unwrap();
    let manifest = f.manifest(
        "[[tools]]\nid='node-runtime'\n[tools.install]\nprovider='brew'\npackage='node'\n[[tools]]\nid='cli'\n[tools.install]\nprovider='npm'\npackage='cli'\nversion='1.2.3'\nruntime_tool='node-runtime'\n",
    );
    let defaults = Inputs {
        search_dirs: vec![f.root.join("homebrew/bin")],
        ..Default::default()
    }
    .detect(&f.host, Some(manifest));
    let request = defaults.choices[1].request.clone().unwrap();
    assert_eq!(request.prefix.as_ref().unwrap(), &f.root.join("homebrew"));
    assert_eq!(
        request.npm_cli.as_ref().unwrap(),
        &cli.canonicalize().unwrap()
    );
    assert!(request.prepare(&f.host).is_ok());
    assert!(!f.host.home.join("calls").exists());
}

#[test]
fn homebrew_keg_uses_the_outer_cli_when_its_npm_links_there() {
    let f = Fixture::new();
    let prefix = f.root.join("homebrew");
    let node = f.program("homebrew/Cellar/node/25.0.0/bin/node");
    let cli = f.program("homebrew/lib/node_modules/npm/bin/npm-cli.js");
    let bin = node.parent().unwrap();
    let inputs = Inputs {
        search_dirs: vec![bin.to_owned()],
        ..Default::default()
    };
    assert!(inputs.npm_candidates(&f.host, None).is_empty());
    std::os::unix::fs::symlink(&cli, bin.join("npm")).unwrap();
    let candidates = inputs.npm_candidates(&f.host, None);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].request.npm_cli.as_ref(), Some(&cli));
    assert_eq!(candidates[0].request.prefix.as_ref(), Some(&prefix));
    fs::remove_file(&cli).unwrap();
    let other_cli = f.program("homebrew/Cellar/node@22/22.0.0/lib/node_modules/npm/bin/npm-cli.js");
    std::os::unix::fs::symlink(other_cli, &cli).unwrap();
    assert!(inputs.npm_candidates(&f.host, None).is_empty());
    assert!(!f.host.home.join("calls").exists());
}
#[test]
fn homebrew_keg_uses_its_adjacent_libexec_npm_cli_but_refuses_another_keg() {
    let f = Fixture::new();
    let node = f.program("homebrew/Cellar/node/26.15.1_2/bin/node");
    let cli =
        f.program("homebrew/Cellar/node/26.15.1_2/libexec/lib/node_modules/npm/bin/npm-cli.js");
    let npm = node.with_file_name("npm");
    std::os::unix::fs::symlink("../libexec/lib/node_modules/npm/bin/npm-cli.js", &npm).unwrap();
    let inputs = Inputs {
        search_dirs: vec![node.parent().unwrap().to_owned()],
        ..Default::default()
    };
    let defaults = inputs.clone().detect(&f.host, None);
    let request = defaults.choices[1].request.clone().unwrap();
    assert_eq!(request.executable, node);
    assert_eq!(request.npm_cli.as_ref(), Some(&cli));
    assert_eq!(request.prefix.as_ref(), Some(&f.root.join("homebrew")));
    assert!(request.prepare(&f.host).is_ok());

    fs::remove_file(&npm).unwrap();
    let other =
        f.program("homebrew/Cellar/node/26.15.1_1/libexec/lib/node_modules/npm/bin/npm-cli.js");
    std::os::unix::fs::symlink(other, &npm).unwrap();
    assert!(inputs.npm_candidates(&f.host, None).is_empty());
    assert!(!f.host.home.join("calls").exists());
}

#[test]
fn runtime_picker_lists_off_path_linuxbrew_without_overriding_a_single_path_runtime() {
    let f = Fixture::new();
    let distro = f.program("distro/bin/node");
    f.program("distro/share/nodejs/npm/bin/npm-cli.js");
    let brew = f.program("homebrew/Cellar/node/26.15.1_2/bin/node");
    f.program("homebrew/Cellar/node/26.15.1_2/lib/node_modules/npm/bin/npm-cli.js");
    let prefix = f.root.join("homebrew");
    let brew_bin = prefix.join("bin");
    fs::create_dir(&brew_bin).unwrap();
    std::os::unix::fs::symlink(&brew, brew_bin.join("node")).unwrap();
    let inputs = Inputs {
        search_dirs: vec![distro.parent().unwrap().to_owned()],
        homebrew_prefix: Some(prefix),
        ..Default::default()
    };
    let manifest = f.manifest("");
    let picker_paths = |inputs: Inputs| {
        edit_provider(&f.host, manifest.clone(), Query::NpmGlobals, inputs)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.request.executable)
            .collect::<Vec<_>>()
    };
    let default_node = |inputs: Inputs| {
        inputs.detect(&f.host, None).choices[1]
            .request
            .as_ref()
            .unwrap()
            .executable
            .clone()
    };
    assert_eq!(
        picker_paths(inputs.clone()),
        vec![distro.clone(), brew.clone()]
    );
    assert_eq!(default_node(inputs.clone()), distro);
    let off_path_only = Inputs {
        search_dirs: vec![],
        ..inputs.clone()
    };
    assert_eq!(picker_paths(off_path_only.clone()), vec![brew.clone()]);
    assert!(default_node(off_path_only).as_os_str().is_empty());

    let on_path = Inputs {
        search_dirs: vec![brew_bin, distro.parent().unwrap().to_owned()],
        ..inputs
    };
    assert_eq!(picker_paths(on_path.clone()), vec![brew, distro]);
    assert!(default_node(on_path).as_os_str().is_empty());
    assert!(!f.host.home.join("calls").exists());
}

#[test]
fn force_linked_versioned_homebrew_node_requires_matching_npm() {
    let f = Fixture::new();
    let node = f.program("homebrew/Cellar/node@22/22.0.0/bin/node");
    let bin = f.root.join("homebrew/bin");
    fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(&node, bin.join("node")).unwrap();
    let cli = f.root.join("homebrew/lib/node_modules/npm/bin/npm-cli.js");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, "DO NOT EXECUTE").unwrap();
    let inputs = Inputs {
        search_dirs: vec![bin],
        ..Default::default()
    };
    assert!(inputs.npm_candidates(&f.host, None).is_empty());

    std::os::unix::fs::symlink(&cli, node.with_file_name("npm")).unwrap();
    let candidates = inputs.npm_candidates(&f.host, None);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].request.npm_cli.as_ref(), Some(&cli));
}
#[test]
fn retained_overrides_are_prepared_without_running_or_silently_replaced() {
    use super::tools::Request;
    use dort_core::tools::inspection::Query;
    let f = Fixture::new();
    f.program("bin/brew");
    let selected = f.program("chosen/brew");
    let request = Request {
        query: Query::BrewFormulae,
        executable: selected.clone(),
        search_dirs: vec![f.root.join("chosen")],
        manifest: None,
        runtime_tool: None,
        npm_cli: None,
        prefix: None,
    };
    let defaults = Inputs {
        search_dirs: vec![f.root.join("bin")],
        overrides: vec![request],
        ..Default::default()
    }
    .detect(&f.host, None);
    assert_eq!(
        defaults.choices[0]
            .request
            .clone()
            .unwrap()
            .prepare(&f.host)
            .unwrap()
            .review()
            .provider
            .executable,
        selected
    );
    assert!(!f.host.home.join("calls").exists());
}

#[test]
fn migrate_legacy_locations_only_after_reviewer_selects_one_shared_scope() {
    use dort_core::local::{
        LocalConfig, NPM_SETTINGS_ID, RepositoryRegistry, ToolSettings, ToolSettingsScope,
    };
    use dort_core::state::WriterLock;
    use dort_core::tools::inspection::Query;
    let f = Fixture::new();
    let repo = f.root.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let manifest = repo.join("dort.toml");
    fs::write(&manifest, "schema=1\n[[tools]]\nid='a'\n[tools.install]\nprovider='npm'\npackage='a'\nversion='1.0.0'\nruntime_tool='legacy-one'\n[[tools]]\nid='b'\n[tools.install]\nprovider='npm'\npackage='b'\nversion='1.0.0'\nruntime_tool='legacy-two'\n").unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &repo).unwrap();
    let mut selected_node = PathBuf::new();
    for n in ["one", "two"] {
        let node = f.program(&format!("{n}/bin/node"));
        let cli = f
            .root
            .join(format!("{n}/lib/node_modules/npm/bin/npm-cli.js"));
        fs::create_dir_all(cli.parent().unwrap()).unwrap();
        fs::write(&cli, "fixture").unwrap();
        let settings = ToolSettings {
            scope: ToolSettingsScope {
                query: Query::NpmGlobals,
                id: format!("legacy-{n}"),
            },
            program: node.clone(),
            search_dirs: vec![node.parent().unwrap().to_owned()],
            npm_cli: Some(cli),
            prefix: Some(f.root.join(n)),
            npm_identity: None,
        };
        LocalConfig::save_tool_settings(&f.host, &lock, manifest.clone(), settings).unwrap();
        if n == "two" {
            selected_node = node;
        }
    }
    drop(lock);
    let input = Inputs {
        search_dirs: vec![selected_node.parent().unwrap().to_owned()],
        ..Default::default()
    };
    let mut edit = super::inspection_defaults::edit_provider(
        &f.host,
        manifest.clone(),
        Query::NpmGlobals,
        input.clone(),
    )
    .unwrap();
    assert_eq!(edit.candidates.len(), 2);
    assert!(edit.request.executable.as_os_str().is_empty());
    assert_eq!(
        LocalConfig::load(&f.host)
            .unwrap()
            .tool_settings(&manifest)
            .len(),
        2
    );
    edit.request = edit
        .candidates
        .iter()
        .find(|c| c.request.executable == selected_node)
        .unwrap()
        .request
        .clone();
    assert!(matches!(
        edit.save(&f.host, Some(&repo), false).unwrap(),
        super::inspection_defaults::SettingsSave::Saved(_)
    ));
    let local = LocalConfig::load(&f.host).unwrap();
    assert_eq!(local.tool_settings(&manifest).len(), 1);
    assert_eq!(local.tool_settings(&manifest)[0].scope.id, NPM_SETTINGS_ID);
    let next = super::inspection_defaults::edit_provider(
        &f.host,
        manifest.clone(),
        Query::NpmGlobals,
        input,
    )
    .unwrap();
    assert_eq!(next.request.executable, selected_node);
    fs::write(&selected_node, "#!/bin/sh\nexit 42\n").unwrap();
    assert!(
        super::inspection_defaults::bind_saved(
            &f.host,
            &manifest,
            &local.tool_settings(&manifest)[0]
        )
        .is_err()
    );
    assert!(!f.host.home.join("calls").exists());
}

#[test]
fn manual_program_has_an_automatic_search_directory_without_a_valid_path() {
    let f = Fixture::new();
    let program = f.program("custom/brew");
    let dirs = super::inspection_defaults::settings_execution_path(
        &program,
        &[f.root.join("missing"), PathBuf::from("relative")],
    );
    assert_eq!(dirs, [program.parent().unwrap().to_owned()]);
    assert!(!f.host.home.join("calls").exists());
}
