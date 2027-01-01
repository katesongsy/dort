use super::*;

#[test]
fn generated_preview_cli_preserves_json_bytes_and_never_writes() {
    let sandbox = Sandbox::new();
    let manifest = r#"schema = 1
[profiles]
available = ["dev"]
[[files]]
id = "settings"
source = "editor.tmpl"
target = "~/settings"
mode = "template"
profiles = ["dev"]
inputs = { name = "\u202efriendly", color = "blue" }
"#;
    let manifest_path = sandbox.manifest(manifest);
    let repo = manifest_path.parent().unwrap();
    let template = "name={{ name }}\ncolor={{ color }}\n\x1b[31m";
    fs::write(repo.join("editor.tmpl"), template).unwrap();
    let preview = || {
        sandbox
            .command()
            .arg("--repo")
            .arg("repository")
            .args(["--json", "files", "preview-generated", "settings"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let bytes = preview();
    assert!(bytes.is_ascii());
    assert_eq!(bytes, preview());
    let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["source"], repo.join("editor.tmpl").to_str().unwrap());
    assert_eq!(
        parsed["destination"],
        sandbox.home.join("settings").to_str().unwrap()
    );
    assert_eq!(parsed["destination_status"], "missing");
    assert_eq!(parsed["drift_status"], "missing");
    assert_eq!(parsed["inputs"]["color"], "blue");
    assert_eq!(
        parsed["rendered"],
        "name=\u{202e}friendly\ncolor=blue\n\x1b[31m"
    );
    sandbox.assert_readonly();
    fs::write(sandbox.home.join("settings"), "private destination bytes").unwrap();
    let result = sandbox
        .command()
        .arg("--repo")
        .arg(repo)
        .args(["files", "preview-generated", "settings"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let result = String::from_utf8(result).unwrap();
    for expected in [
        "Status: Unrecorded existing file",
        "No files written.",
        "color = \"blue\" (dort.toml)",
        "name=\\u{202e}friendly",
        "\\u{1b}[31m",
    ] {
        assert!(result.contains(expected), "{result:?} lacks {expected:?}");
    }
    assert!(!result.contains("private destination bytes"));
    assert_eq!(
        fs::read_to_string(sandbox.home.join("settings")).unwrap(),
        "private destination bytes"
    );
    assert_eq!(
        fs::read_to_string(repo.join("editor.tmpl")).unwrap(),
        template
    );
    assert_eq!(fs::read_to_string(&manifest_path).unwrap(), manifest);
    assert_eq!(fs::read_dir(&sandbox.home).unwrap().count(), 1);
    assert_eq!(fs::read_dir(repo).unwrap().count(), 2);
}

#[test]
fn inline_generated_preview_uses_manifest_template_in_human_and_json_output() {
    let sandbox = Sandbox::new();
    sandbox.manifest(
        r#"schema = 1
[[files]]
id = "settings"
mode = "template"
template = "theme=[{{ theme }}]\n"
target = "~/settings"
inputs = { theme = " dark " }
"#,
    );
    let preview = |json| {
        let mut command = sandbox.command();
        command.args(["--repo", "repository"]);
        if json {
            command.arg("--json");
        }
        command
            .args(["files", "preview-generated", "settings"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let human = String::from_utf8(preview(false)).unwrap();
    assert!(human.contains("Source: Inline template in dort.toml"));
    assert!(human.contains("Rendered output\ntheme=[ dark ]\n"));
    let json: serde_json::Value = serde_json::from_slice(&preview(true)).unwrap();
    assert_eq!(json["source"], serde_json::Value::Null);
    assert_eq!(json["rendered"], "theme=[ dark ]\n");
    assert!(!sandbox.home.join("settings").exists());
    sandbox.assert_readonly();
}

#[test]
fn malformed_generated_declarations_do_not_echo_manifest_text() {
    let sandbox = Sandbox::new();
    let path = sandbox.manifest(
        r#"schema = 1
[[files]]
id = "settings"
mode = "template"
template = ["password=do-not-print-this"]
target = "~/settings"
"#,
    );
    let error = sandbox
        .command()
        .args(["manifest", "check", "--manifest"])
        .arg(path)
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let error = String::from_utf8(error).unwrap();
    assert!(error.contains("Invalid TOML"));
    assert!(!error.contains("do-not-print-this"));
    sandbox.assert_readonly();
}

#[test]
fn generated_deployment_cli_reviews_then_requires_yes_and_never_replaces() {
    use dort_core::{
        context::HostContext,
        local::RepositoryRegistry,
        platform::{Architecture, Platform},
        state::WriterLock,
    };
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        r#"schema = 1
[[files]]
id = "settings"
mode = "template"
source = "file.tmpl"
target = "~/settings"
permissions = "0644"
"#,
    );
    let root = manifest.parent().unwrap();
    let expected = " x=外\t\r\nEND\x1b  ";
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join("file.tmpl"), expected).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), root).unwrap();
    let destination = sandbox.home.join("settings");
    let command = || {
        let mut cmd = sandbox.command();
        cmd.args([
            "--repo",
            "repository",
            "files",
            "deploy-generated",
            "settings",
        ]);
        cmd
    };
    let human = command().arg("--dry-run").assert().success();
    assert!(String::from_utf8_lossy(&human.get_output().stdout).contains("END\\x1b\\x20\\x20"));
    let preview = command()
        .args(["--json", "--dry-run", "--yes"])
        .assert()
        .success();
    let preview: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(preview["rendered"], expected);
    assert_eq!(preview["destination"], destination.to_str().unwrap());
    assert_eq!(preview["permissions"], "0644");
    let declined = command()
        .arg("--json")
        .write_stdin("yes\n")
        .assert()
        .code(2)
        .stdout("");
    assert!(String::from_utf8_lossy(&declined.get_output().stderr).contains("requires --yes"));
    assert!(!destination.exists());
    let receipt = command().args(["--json", "--yes"]).assert().success();
    let receipt: serde_json::Value = serde_json::from_slice(&receipt.get_output().stdout).unwrap();
    assert_eq!(receipt["destination"], destination.to_str().unwrap());
    assert_eq!(receipt["directory_synced"], true);
    assert!(receipt["record_warning"].is_null());
    let status = || {
        let result = sandbox
            .command()
            .args([
                "--repo",
                "repository",
                "--json",
                "files",
                "preview-generated",
                "settings",
            ])
            .assert()
            .success();
        let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        json["drift_status"].as_str().unwrap().to_owned()
    };
    assert_eq!(status(), "up_to_date");
    assert_eq!(fs::read(&destination).unwrap(), expected.as_bytes());
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
        0o644
    );
    let blocked = command().arg("--yes").assert().code(2);
    let error = String::from_utf8_lossy(&blocked.get_output().stderr);
    assert!(
        error.contains(&format!("A file already exists at {destination:?}")),
        "{error}"
    );
    assert!(
        error.contains("dort files preview-generated settings"),
        "{error}"
    );
    assert_eq!(fs::read(&destination).unwrap(), expected.as_bytes());
    fs::write(root.join("file.tmpl"), "changed").unwrap();
    assert_eq!(status(), "update_available");
    fs::write(&destination, "changed").unwrap();
    assert_eq!(status(), "locally_edited");
    fs::remove_file(&destination).unwrap();
    assert_eq!(status(), "locally_deleted");
    let blocked = command().arg("--yes").assert().code(2);
    let error = String::from_utf8_lossy(&blocked.get_output().stderr);
    assert!(
        error.contains(&format!(
            "The previously deployed file at {destination:?} is missing"
        )),
        "{error}"
    );
    assert!(
        error.contains("dort --dry-run files recreate-generated settings"),
        "{error}"
    );
    assert!(!destination.exists());
}

#[test]
fn tracked_generated_update_cli_is_reviewed_scoped_and_single_use() {
    use dort_core::{
        context::HostContext,
        local::RepositoryRegistry,
        platform::{Architecture, Platform},
        state::WriterLock,
    };
    let sandbox = Sandbox::new();
    let manifest_text = "schema = 1\n[profiles]\navailable = ['work']\n[[files]]\nid = 'settings'\nmode = 'template'\nsource = 'file.tmpl'\ntarget = '~/settings'\n";
    let manifest = sandbox.manifest(manifest_text);
    let root = manifest.parent().unwrap();
    let template = root.join("file.tmpl");
    fs::create_dir(root.join(".git")).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), root).unwrap();
    fs::write(&template, b"old config\n").unwrap();
    sandbox
        .command()
        .args(["files", "deploy-generated", "settings", "--yes"])
        .assert()
        .success();
    let dest = sandbox.home.join("settings");
    let update = || {
        let mut cmd = sandbox.command();
        cmd.args([
            "--repo",
            "repository",
            "files",
            "update-generated",
            "settings",
        ]);
        cmd
    };
    let changed = "new config\t=\x1b\\  ";
    fs::write(&template, changed).unwrap();
    let preview = update()
        .args(["--profile", "work", "--json", "--dry-run", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["read_only"], true);
    assert!(
        json["active_profiles"]
            .as_array()
            .unwrap()
            .contains(&"work".into())
    );
    let text = json["review"].as_str().unwrap();
    assert!(text.contains("Final newline: Yes -> No"));
    assert!(text.contains("OLD | old\\x20config\\n"));
    assert!(text.contains("NEW | new\\x20config\\t=\\x1b\\\\\\x20\\x20"));
    assert!(!text.contains('\x1b'));
    update().arg("--json").assert().code(2).stdout("");
    assert_eq!(fs::read(&dest).unwrap(), b"old config\n");
    assert_eq!(
        fs::read_dir(&sandbox.home)
            .unwrap()
            .filter(|r| r
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".dort-generated"))
            .count(),
        0
    );

    fs::write(&template, " ".repeat(20_000)).unwrap();
    let oversized = update().arg("--yes").assert().code(2);
    assert!(
        String::from_utf8_lossy(&oversized.get_output().stderr)
            .contains("full update review is too large")
    );
    assert_eq!(fs::read(&dest).unwrap(), b"old config\n");

    fs::write(&template, changed).unwrap();
    let receipt = update().args(["--json", "--yes"]).assert().success();
    let json: serde_json::Value = serde_json::from_slice(&receipt.get_output().stdout).unwrap();
    assert_eq!(json["outcome"], "updated");
    let private = json["location"]["artifact"].as_str().unwrap();
    assert_eq!(fs::read(private).unwrap(), b"old config\n");
    assert_eq!(fs::read(&dest).unwrap(), changed.as_bytes());
    update().arg("--yes").assert().code(2);

    fs::write(&manifest, format!("{manifest_text}permissions = '0644'\n")).unwrap();
    let reviewed = update().arg("--dry-run").assert().success();
    let text = String::from_utf8_lossy(&reviewed.get_output().stdout);
    assert!(text.contains("Permissions: 0600 -> 0644"));
    assert!(text.contains("No content change."));
    update().arg("--yes").assert().success();
    assert_eq!(
        fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(fs::read(&dest).unwrap(), changed.as_bytes());

    fs::write(&dest, b"local edit").unwrap();
    let drift = update().arg("--yes").assert().code(2);
    assert!(String::from_utf8_lossy(&drift.get_output().stderr).contains("Local edits"));
    assert_eq!(fs::read(&dest).unwrap(), b"local edit");

    let explicit = |action: &str| {
        let mut cmd = sandbox.command();
        cmd.args([
            "--repo",
            "repository",
            "files",
            action,
            "settings",
            "--profile",
            "work",
        ]);
        cmd
    };
    use std::os::unix::fs::MetadataExt;
    let replace = "replace-generated";
    let recreate = "recreate-generated";
    explicit(recreate).arg("--yes").assert().code(2);
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o640)).unwrap();
    let local = fs::metadata(&dest).unwrap();
    let preview = explicit(replace)
        .args(["--json", "--dry-run", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["action"], "replace");
    assert_eq!(json["deployed_permissions"], "0640");
    assert_eq!(json["recorded_permissions"], "0644");
    assert!(
        json["review"]
            .as_str()
            .unwrap()
            .contains("OLD | local\\x20edit")
    );
    explicit(replace).arg("--json").assert().code(2).stdout("");
    assert_eq!(fs::read(&dest).unwrap(), b"local edit");
    assert_eq!(fs::metadata(&dest).unwrap().ino(), local.ino());
    let receipt = explicit(replace)
        .args(["--json", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&receipt.get_output().stdout).unwrap();
    assert_eq!(json["location"]["action"], "replace");
    let private = json["location"]["artifact"].as_str().unwrap();
    assert_eq!(fs::read(private).unwrap(), b"local edit");
    assert_eq!(fs::metadata(private).unwrap().ino(), local.ino());
    assert_eq!(fs::metadata(private).unwrap().mode() & 0o7777, 0o640);
    assert_eq!(fs::read(&dest).unwrap(), changed.as_bytes());
    explicit(replace).arg("--yes").assert().code(2);

    fs::remove_file(&dest).unwrap();
    update().arg("--yes").assert().code(2);
    explicit(replace).arg("--yes").assert().code(2);
    explicit(recreate).arg("--json").assert().code(2).stdout("");
    let preview = explicit(recreate)
        .args(["--json", "--dry-run", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["action"], "recreate");
    assert!(json["deployed_permissions"].is_null());
    let review = json["review"].as_str().unwrap();
    assert!(review.contains("Detected: Local file deleted"));
    assert!(review.contains("NEW | new\\x20config\\t=\\x1b\\\\\\x20\\x20"));
    assert!(!review.contains("OLD |"));
    assert!(!dest.exists());
    let receipt = explicit(recreate)
        .args(["--json", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&receipt.get_output().stdout).unwrap();
    assert_eq!(json["location"]["action"], "recreate");
    assert!(!std::path::Path::new(json["location"]["artifact"].as_str().unwrap()).exists());
    assert_eq!(fs::read(&dest).unwrap(), changed.as_bytes());
    let live = fs::metadata(&dest).unwrap();
    assert_eq!(live.mode() & 0o7777, 0o644);
    explicit(recreate).arg("--yes").assert().code(2);
    assert_eq!(fs::metadata(&dest).unwrap().ino(), live.ino());
}

#[test]
fn unrecorded_generated_replacement_cli_reviews_then_replaces_and_records() {
    use dort_core::{
        context::HostContext,
        local::RepositoryRegistry,
        platform::{Architecture, Platform},
        state::WriterLock,
    };
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema = 1\n[[files]]\nid = 'settings'\nmode = 'template'\nsource = 'file.tmpl'\ntarget = '~/settings'\npermissions = '0644'\n",
    );
    let root = manifest.parent().unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), root).unwrap();
    fs::write(root.join("file.tmpl"), b"template output\n").unwrap();
    let dest = sandbox.home.join("settings");
    let old = b"existing local\n";
    fs::write(&dest, old).unwrap();
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o640)).unwrap();
    let inode = fs::metadata(&dest).unwrap().ino();
    let command = |action: &str| {
        let mut cmd = sandbox.command();
        cmd.args(["--repo", "repository", "files", action, "settings"]);
        cmd
    };
    for action in ["deploy-generated", "update-generated", "recreate-generated"] {
        command(action).arg("--yes").assert().code(2);
    }
    assert_eq!(fs::read(&dest).unwrap(), old);

    let preview = command("replace-generated")
        .args(["--json", "--dry-run", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["action"], "replace");
    assert_eq!(json["detected"], "unrecorded_existing");
    assert_eq!(json["deployed_permissions"], "0640");
    assert_eq!(json["proposed_permissions"], "0644");
    assert!(json["recorded_permissions"].is_null());
    let review = json["review"].as_str().unwrap();
    assert!(review.contains("Detected: Unrecorded existing file"));
    assert!(review.contains("Permissions: 0640 -> 0644"));
    assert!(review.contains("Last deployed permissions: None recorded"));
    assert!(review.contains("Retain local file at"));
    assert!(review.contains("OLD | existing\\x20local\\n"));
    assert!(review.contains("NEW | template\\x20output\\n"));
    assert_eq!(fs::read(&dest).unwrap(), old);

    let receipt = command("replace-generated")
        .args(["--json", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&receipt.get_output().stdout).unwrap();
    assert_eq!(json["location"]["action"], "replace");
    let private = json["location"]["artifact"].as_str().unwrap();
    assert_eq!(fs::read(private).unwrap(), old);
    assert_eq!(fs::metadata(private).unwrap().ino(), inode);
    assert_eq!(fs::metadata(private).unwrap().mode() & 0o7777, 0o640);
    assert_eq!(fs::read(&dest).unwrap(), b"template output\n");
    assert_eq!(fs::metadata(&dest).unwrap().mode() & 0o7777, 0o644);

    let status = sandbox
        .command()
        .args([
            "--repo",
            "repository",
            "--json",
            "files",
            "preview-generated",
            "settings",
        ])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&status.get_output().stdout).unwrap();
    assert_eq!(json["drift_status"], "up_to_date");
    for action in ["deploy-generated", "update-generated", "recreate-generated"] {
        command(action).arg("--yes").assert().code(2);
    }
    assert_eq!(fs::read(&dest).unwrap(), b"template output\n");
}

#[test]
fn file_backed_jinja_cli_reports_escaped_input_sources_before_deploy_and_update() {
    use dort_core::{context::HostContext, local::RepositoryRegistry, state::WriterLock};

    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        r#"schema = 1
[[files]]
id = "settings"
mode = "template"
source = "file.tmpl"
target = "~/settings"
syntax = "jinja"
inputs = { theme = "a\u001bb\n" }
"#,
    );
    let root = manifest.parent().unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        dort_core::platform::Platform::detect().unwrap(),
        dort_core::platform::Architecture::detect().unwrap(),
    )
    .unwrap();
    RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), root).unwrap();
    let template = root.join("file.tmpl");
    let source = concat!(
        "{% if inputs.unset is not defined %}",
        "{% for item in [host.os, host.arch, inputs.theme] %}{{ item }}{% endfor %}",
        "{% endif %}"
    );
    fs::write(&template, source).unwrap();
    let destination = sandbox.home.join("settings");
    let expected = format!(
        "{}{}a\u{1b}b\n",
        host.platform.as_str(),
        host.architecture.as_str()
    );
    let command = |verb: &str| {
        let mut cmd = sandbox.command();
        cmd.arg("--repo")
            .arg(root)
            .args(["files", verb, "settings"]);
        cmd
    };
    let provenance = |report: &str| {
        assert!(
            report.contains("inputs.theme = \"a\\u{1b}b\\n\" (dort.toml)"),
            "{report}"
        );
        assert!(
            report.contains(&format!(
                "host.os = \"{}\" (this host)",
                host.platform.as_str()
            )),
            "{report}"
        );
        assert!(!report.contains('\u{1b}'), "{report}");
    };
    let preview = command("preview-generated")
        .arg("--json")
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(json["rendered"], expected);
    assert_eq!(json["inputs"]["theme"], "a\u{1b}b\n");
    assert_eq!(
        json["resolved_inputs"]["inputs.theme"]["provenance"],
        "manifest"
    );
    let inputs = json["resolved_inputs"].as_object().unwrap();
    for key in ["os", "arch", "user", "hostname", "home", "config_home"] {
        let value = &inputs[&format!("host.{key}")];
        assert_eq!(value["provenance"]["host"], key);
        assert!(!value["value"].as_str().unwrap().is_empty());
    }
    assert_eq!(inputs["host.home"]["value"], sandbox.home.to_str().unwrap());
    assert_eq!(
        inputs["host.config_home"]["value"],
        sandbox.home.join(".config").to_str().unwrap()
    );
    let preview = command("preview-generated").assert().success();
    provenance(std::str::from_utf8(&preview.get_output().stdout).unwrap());
    let deploy = command("deploy-generated")
        .arg("--dry-run")
        .assert()
        .success();
    provenance(std::str::from_utf8(&deploy.get_output().stdout).unwrap());
    assert!(!destination.exists());
    command("deploy-generated").arg("--yes").assert().success();
    assert_eq!(fs::read(&destination).unwrap(), expected.as_bytes());

    fs::write(&template, format!("{source}{{{{ host.nonexistent }}}}")).unwrap();
    let rejected = command("update-generated").arg("--yes").assert().code(2);
    assert!(
        String::from_utf8_lossy(&rejected.get_output().stderr)
            .contains("refers to a name that has no value")
    );
    assert_eq!(fs::read(&destination).unwrap(), expected.as_bytes());
    fs::write(&template, format!("{source}updated")).unwrap();
    let original = fs::read_to_string(&manifest).unwrap();
    let oversized = original.replace(
        " }",
        &format!(", unused = \"{}\" }}", "\\u001b".repeat(16_000)),
    );
    fs::write(&manifest, oversized).unwrap();
    let blocked = command("update-generated").arg("--yes").assert().code(2);
    assert!(
        String::from_utf8_lossy(&blocked.get_output().stderr)
            .contains("full update review is too large")
    );
    assert_eq!(fs::read(&destination).unwrap(), expected.as_bytes());
    fs::write(&manifest, original).unwrap();
    let review = command("update-generated")
        .arg("--dry-run")
        .assert()
        .success();
    provenance(std::str::from_utf8(&review.get_output().stdout).unwrap());
    let review = command("update-generated")
        .args(["--dry-run", "--json"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&review.get_output().stdout).unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(json["read_only"], true);
    assert_eq!(
        json["resolved_inputs"],
        serde_json::Value::Object(inputs.clone())
    );
    provenance(json["review"].as_str().unwrap());
    assert_eq!(fs::read(&destination).unwrap(), expected.as_bytes());
    command("update-generated").arg("--yes").assert().success();
    assert_eq!(
        fs::read(&destination).unwrap(),
        format!("{expected}updated").as_bytes()
    );
}

#[test]
fn delete_generated_reviews_read_only_then_removes_only_the_mapping() {
    use dort_core::{
        context::HostContext, local::RepositoryRegistry, platform::Platform, state::WriterLock,
    };
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema = 1\n[[files]]\nid = 'settings'\nmode = 'template'\nsource = 'templates/settings'\ntarget = '~/settings'\n\n[[files]]\nid = 'shell'\nmode = 'link'\nsource = 'shell.sh'\ntarget = '~/.shell'\n",
    );
    let root = manifest.parent().unwrap().to_path_buf();
    fs::create_dir(root.join(".git")).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::detect().unwrap(),
        dort_core::platform::Architecture::detect().unwrap(),
    )
    .unwrap();
    RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), &root).unwrap();
    fs::create_dir(root.join("templates")).unwrap();
    let template = root.join("templates/settings");
    fs::write(&template, b"theme=dark\n").unwrap();
    let destination = sandbox.home.join("settings");
    fs::write(&destination, b"deployed\n").unwrap();
    let original = fs::read_to_string(&manifest).unwrap();
    let command = |id: &str| {
        let mut command = sandbox.command();
        command.args(["--repo", "repository", "files", "delete-generated", id]);
        command
    };

    let review = command("settings").arg("--dry-run").assert().success();
    let text = std::str::from_utf8(&review.get_output().stdout)
        .unwrap()
        .to_owned();
    assert!(
        text.contains("Delete generated file mapping \"settings\""),
        "{text}"
    );
    assert!(
        text.contains(&format!("Deployed file: {destination:?}")),
        "{text}"
    );
    assert!(
        text.contains("Template file: \"templates/settings\""),
        "{text}"
    );
    assert!(text.contains("stay in place"), "{text}");
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);

    let review = command("settings")
        .args(["--dry-run", "--json"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&review.get_output().stdout).unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(json["read_only"], true);
    assert_eq!(json["id"], "settings");
    assert_eq!(json["destination"], destination.to_str().unwrap());
    assert_eq!(json["template"], "templates/settings");
    assert!(json["review"].as_str().unwrap().contains("stay in place"));
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);

    let refused = command("shell").arg("--dry-run").assert().code(2);
    assert!(
        String::from_utf8_lossy(&refused.get_output().stderr)
            .contains("mode = \"template\" mappings only")
    );

    let refused = command("settings").assert().code(2);
    assert!(
        String::from_utf8_lossy(&refused.get_output().stderr).contains("--yes in JSON/nonterminal")
    );
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);

    let deleted = command("settings")
        .args(["--json", "--yes"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&deleted.get_output().stdout).unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(json["id"], "settings");
    assert!(json["backup"].as_str().unwrap().ends_with("before.toml"));
    assert_eq!(
        fs::read_to_string(json["backup"].as_str().unwrap()).unwrap(),
        original
    );
    let saved = fs::read_to_string(&manifest).unwrap();
    assert!(!saved.contains("id = 'settings'"), "{saved}");
    assert!(saved.contains("id = 'shell'"), "{saved}");
    assert_eq!(fs::read(&destination).unwrap(), b"deployed\n");
    assert_eq!(fs::read(&template).unwrap(), b"theme=dark\n");

    let gone = command("settings").arg("--dry-run").assert().code(2);
    assert!(String::from_utf8_lossy(&gone.get_output().stderr).contains("no longer exists"));
}

#[test]
fn generated_recovery_is_a_read_only_no_op_when_nothing_is_pending() {
    let sandbox = Sandbox::new();
    for flags in [["--json", "--dry-run"], ["--json", "--yes"]] {
        let result = sandbox
            .command()
            .args(flags)
            .args(["recovery", "recover-update"])
            .assert()
            .success();
        let json: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert_eq!(json["outcome"], "no_pending_update");
    }
    sandbox.assert_readonly();
}

#[test]
fn archive_generated_preserves_a_damaged_pending_record_and_clears_the_gate() {
    for (kind, name) in [
        ("update", "generated-update.json"),
        ("conversion", "generated-convert.json"),
    ] {
        let sandbox = Sandbox::new();
        let state = sandbox.home.join(".local/state/dort");
        fs::create_dir_all(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let pending = state.join(name);
        let original = b"torn private record \xff";
        fs::write(&pending, original).unwrap();
        fs::set_permissions(&pending, fs::Permissions::from_mode(0o600)).unwrap();
        let command = || {
            let mut run = sandbox.command();
            run.args(["--json", "recovery", "archive-generated", kind]);
            run
        };
        let review = command().arg("--dry-run").assert().success();
        let review: serde_json::Value =
            serde_json::from_slice(&review.get_output().stdout).unwrap();
        assert_eq!(review["read_only"], true);
        let id = review["operation_id"].as_str().unwrap();
        let archive = Path::new(review["archive"].as_str().unwrap());
        let text = review["review"].as_str().unwrap();
        assert!(text.contains("cannot verify"), "{text}");
        assert!(!text.contains("torn private record"), "{text}");
        assert!(!archive.exists());
        assert_eq!(fs::read(&pending).unwrap(), original);
        sandbox
            .command()
            .args(["recovery", "list"])
            .assert()
            .code(4);
        command().arg("--yes").assert().code(2);
        command()
            .args(["--yes", "--confirm-operation", "wrong-id"])
            .assert()
            .code(2);
        command().args(["--confirm-operation", id]).assert().code(2);
        assert!(!archive.exists());
        fs::write(&pending, b"different damaged record").unwrap();
        command()
            .args(["--yes", "--confirm-operation", id])
            .assert()
            .code(2);
        assert_eq!(fs::read(&pending).unwrap(), b"different damaged record");
        let fresh = command().arg("--dry-run").assert().success();
        let fresh: serde_json::Value = serde_json::from_slice(&fresh.get_output().stdout).unwrap();
        let fresh_id = fresh["operation_id"].as_str().unwrap();
        let archive = Path::new(fresh["archive"].as_str().unwrap());
        assert_ne!(id, fresh_id);
        command()
            .args(["--yes", "--confirm-operation", fresh_id])
            .assert()
            .success();
        assert!(!pending.exists());
        assert_eq!(fs::read(archive).unwrap(), b"different damaged record");
        assert_eq!(
            fs::metadata(archive).unwrap().permissions().mode() & 0o777,
            0o600
        );
        sandbox
            .command()
            .args(["recovery", "list"])
            .assert()
            .success();
        let history = sandbox
            .command()
            .args(["--json", "history"])
            .assert()
            .success();
        let history = String::from_utf8_lossy(&history.get_output().stdout);
        assert!(history.contains(fresh_id), "{history}");
        assert!(history.contains("succeeded"), "{history}");
    }
}

#[test]
fn archive_generated_refuses_a_pending_symlink() {
    let sandbox = Sandbox::new();
    let state = sandbox.home.join(".local/state/dort");
    fs::create_dir_all(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let pending = state.join("generated-update.json");
    let evidence = sandbox.home.join("evidence");
    fs::write(&evidence, "keep this file").unwrap();
    std::os::unix::fs::symlink(&evidence, &pending).unwrap();
    let refused = sandbox
        .command()
        .args(["recovery", "archive-generated", "update", "--dry-run"])
        .assert()
        .code(2);
    assert!(String::from_utf8_lossy(&refused.get_output().stderr).contains("private regular file"));
    assert_eq!(fs::read_link(&pending).unwrap(), evidence);
    assert_eq!(fs::read_to_string(evidence).unwrap(), "keep this file");
}
#[test]
fn convert_generated_reviews_read_only_then_removes_the_original() {
    use dort_core::{
        context::HostContext, local::RepositoryRegistry, platform::Platform, state::WriterLock,
    };
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema = 1\n[[files]]\nid = 'settings'\nmode = 'link'\nsource = 'settings.sh'\ntarget = '~/settings'\n",
    );
    let root = manifest.parent().unwrap().to_path_buf();
    fs::create_dir(root.join(".git")).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::detect().unwrap(),
        dort_core::platform::Architecture::detect().unwrap(),
    )
    .unwrap();
    RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), &root).unwrap();
    let source = root.join("settings.sh");
    fs::write(&source, b"keep\n").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
    let destination = sandbox.home.join("settings");
    std::os::unix::fs::symlink(&source, &destination).unwrap();
    let convert = || {
        let mut command = sandbox.command();
        command.args([
            "--repo",
            "repository",
            "files",
            "convert-generated",
            "settings",
        ]);
        command
    };

    let review = convert().arg("--dry-run").assert().success();
    let text = std::str::from_utf8(&review.get_output().stdout)
        .unwrap()
        .to_owned();
    assert!(text.contains("Review conversion: settings"), "{text}");
    assert!(
        text.contains("Template file: \"templates/settings.jinja\""),
        "{text}"
    );
    assert!(text.contains("SAME | keep\\n"), "{text}");
    assert!(
        text.contains("4. Remove the original source file unless another mapping still uses it."),
        "{text}"
    );
    assert!(
        fs::symlink_metadata(&destination)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!root.join("templates").exists());

    let review = convert().args(["--dry-run", "--json"]).assert().success();
    let json: serde_json::Value = serde_json::from_slice(&review.get_output().stdout).unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(json["read_only"], true);
    assert_eq!(json["permissions"], "0644");
    assert_eq!(json["template_permissions"], "0644");
    assert_eq!(json["source"], serde_json::json!(source));
    assert!(json.get("retained").is_none());
    let review = json["review"].as_str().unwrap();
    assert!(
        review.contains("4. Remove the original source file"),
        "{review}"
    );
    assert!(!review.contains("Retained link target"), "{review}");
    assert!(review.contains("End of conversion review"), "{review}");
    assert_eq!(fs::read(&source).unwrap(), b"keep\n");

    let outcome = convert().arg("--yes").assert().success();
    let text = std::str::from_utf8(&outcome.get_output().stdout).unwrap();
    assert!(
        text.contains("Review and commit the repository changes in Git."),
        "{text}"
    );
    assert_eq!(
        fs::symlink_metadata(&source).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert!(fs::symlink_metadata(&destination).unwrap().is_file());
    assert_eq!(fs::read(&destination).unwrap(), b"keep\n");
    assert_eq!(
        fs::read(root.join("templates/settings.jinja")).unwrap(),
        b"keep\n"
    );
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
        0o644
    );
    let manifest = fs::read_to_string(&manifest).unwrap();
    assert!(manifest.contains("mode = \"template\""), "{manifest}");

    sandbox
        .command()
        .args(["recovery", "recover-conversion", "--dry-run"])
        .assert()
        .success();
}
