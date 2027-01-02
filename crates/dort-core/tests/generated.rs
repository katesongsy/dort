mod support;

use dort_core::{
    Manifest,
    generated::{DestinationStatus, Preview},
    planner::{self, Request},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
};
use support::TestHome;

const DECLARATION: &str = r#"
schema = 1

[[files]]
id = "settings"
mode = "template"
source = "templates/settings"
target = "~/.config/editor/settings"
"#;

struct Fixture {
    home: TestHome,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let home = TestHome::new();
        let repo = home.repository("repo");
        fs::create_dir(repo.join("templates")).unwrap();
        let fixture = Self { home, repo };
        fixture.manifest("");
        fixture
    }

    fn manifest(&self, extra: &str) {
        fs::write(self.repo.join("dort.toml"), format!("{DECLARATION}{extra}")).unwrap();
    }

    fn template(&self, bytes: impl AsRef<[u8]>) {
        fs::write(self.repo.join("templates/settings"), bytes).unwrap();
    }

    fn preview(&self) -> dort_core::Result<Preview> {
        Preview::prepare(&self.home.host, &self.repo, "settings")
    }

    fn error(&self, expected: &str) -> String {
        let error = self.preview().unwrap_err().to_string();
        assert!(error.contains(expected), "{error:?} lacks {expected:?}");
        error
    }
}

#[test]
fn literal_render_uses_platform_source_and_leaves_missing_destination_alone() {
    let f = Fixture::new();
    f.manifest(
        r#"
inputs = { theme = "暗い", format = "{{ theme }}", empty = "" }
permissions = "0644"
overrides = { linux = "templates/linux" }
"#,
    );
    f.template("base must not appear");
    let source = f.repo.join("templates/linux");
    let template = "theme={{ theme }}\r\nformat=[{{ format }}]{{ empty }}\n{\"raw\":{}}\n";
    fs::write(&source, template).unwrap();
    let preview = f.preview().unwrap();
    assert_eq!(preview.source.as_ref(), Some(&source));
    assert_eq!(
        preview.destination,
        f.home.host.home.join(".config/editor/settings")
    );
    assert_eq!(preview.destination_status, DestinationStatus::Missing);
    assert_eq!(preview.permissions.as_deref(), Some("0644"));
    assert_eq!(
        preview.rendered.as_bytes(),
        "theme=暗い\r\nformat=[{{ theme }}]\n{\"raw\":{}}\n".as_bytes()
    );
    assert_eq!(
        preview
            .inputs
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["empty", "format", "theme"]
    );
    assert_eq!(
        serde_json::to_vec(&preview).unwrap(),
        serde_json::to_vec(&f.preview().unwrap()).unwrap()
    );
    assert_eq!(fs::read(&source).unwrap(), template.as_bytes());
    assert_eq!(fs::read_dir(&f.home.host.home).unwrap().count(), 0);
    let plan = planner::plan(planner::observe(&f.home.host, &f.repo, &[], Request::Apply).unwrap());
    let row = &plan.files[0];
    assert!(!plan.has_blockers(), "templates are not link blockers");
    assert!(row.blockers.is_empty());
    assert!(
        row.note
            .is_some_and(|note| note.contains("Files / Generated")),
        "{row:?}"
    );
}

#[test]
fn destination_status_uses_only_metadata() {
    let f = Fixture::new();
    f.template("new configuration");
    let destination = f.preview().unwrap().destination;
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, b"password=cannot-appear\xff").unwrap();
    let preview = f.preview().unwrap();
    assert_eq!(preview.destination_status, DestinationStatus::Existing);
    assert!(
        !serde_json::to_string(&preview)
            .unwrap()
            .contains("cannot-appear")
    );
    assert_eq!(
        fs::read(&destination).unwrap(),
        b"password=cannot-appear\xff"
    );
    fs::remove_file(&destination).unwrap();
    symlink("not-present", &destination).unwrap();
    assert_eq!(
        f.preview().unwrap().destination_status,
        DestinationStatus::Blocked
    );
    fs::remove_file(&destination).unwrap();
    fs::remove_dir(destination.parent().unwrap()).unwrap();
    symlink(&f.repo, destination.parent().unwrap()).unwrap();
    assert_eq!(
        f.preview().unwrap().destination_status,
        DestinationStatus::Blocked
    );
    fs::write(
        f.repo.join("dort.toml"),
        DECLARATION.replace("~/.config/editor/settings", "~/.ssh/config"),
    )
    .unwrap();
    assert_eq!(
        f.preview().unwrap().destination_status,
        DestinationStatus::Blocked
    );
}

#[test]
fn errors_guide_missing_inputs_and_reject_expressions_without_echoing_text() {
    let f = Fixture::new();
    f.template("{{ absent }}");
    assert!(
        f.error("These template inputs have no values: absent")
            .contains("Set them in the generated file editor")
    );
    for (expression, expected) in [
        ("{{ env.HOME }}", "Use substitutions, conditions"),
        ("{{ name | unsafe }}", "Use substitutions, conditions"),
        ("{{ unsafe\x1b[31m }}", "syntax error"),
        ("{{ unsafe", "syntax error"),
        ("{{ {{ unsafe }} }}", "Use substitutions, conditions"),
    ] {
        f.template(expression);
        assert!(!f.error(expected).contains("unsafe"));
    }
    f.template(b"invalid\xffUTF-8");
    f.error("must be UTF-8");
    f.manifest("inputs = { a = 42 }\n");
    f.error("Use literal strings");
    fs::write(
        f.repo.join("dort.toml"),
        DECLARATION.replace("template", "link"),
    )
    .unwrap();
    f.error("requires a file with mode");
    assert!(
        !serde_json::to_string(&Manifest::parse(DECLARATION).unwrap())
            .unwrap()
            .contains("inputs")
    );
    assert!(
        Manifest::parse(&format!(
            "{}inputs = {{ a = 'x' }}",
            DECLARATION.replace("template", "link")
        ))
        .is_err()
    );
}

#[test]
fn limits_count_utf8_bytes_and_allow_the_exact_boundary() {
    let f = Fixture::new();
    f.template("é".repeat(32 * 1024));
    assert_eq!(f.preview().unwrap().rendered.len(), 64 * 1024);
    f.template("é".repeat(32 * 1024 + 1));
    f.error("exceeds 64 KiB");
    let value = "é".repeat(8 * 1024);
    f.manifest(&format!("inputs = {{ v = '{value}x' }}"));
    f.template("{{ v }}");
    f.error("exceeds 16 KiB");
    f.manifest(&format!("inputs = {{ v = '{value}' }}"));
    f.template("{{ v }}".repeat(8));
    assert_eq!(f.preview().unwrap().rendered.len(), 128 * 1024);
    f.template(format!("{}x", "{{ v }}".repeat(8)));
    f.error("generated text is larger than 128 KiB");
}

#[test]
fn unsafe_and_sensitive_sources_never_render() {
    let f = Fixture::new();
    let missing = f.error("Generated file \"settings\": Template source is missing");
    assert!(missing.contains("Restore the source file"), "{missing}");
    let source = f.repo.join("templates/settings");
    let alternate = f.repo.join("other");
    fs::write(&alternate, "private configuration").unwrap();
    symlink(&alternate, &source).unwrap();
    f.error("regular file without links");
    fs::remove_file(&source).unwrap();
    fs::hard_link(&alternate, &source).unwrap();
    f.error("regular file without links");
    fs::remove_file(&source).unwrap();
    fs::create_dir(&source).unwrap();
    f.error("regular file without links");
    fs::remove_dir(&source).unwrap();
    f.template("private configuration");
    fs::set_permissions(&source, fs::Permissions::from_mode(0o4700)).unwrap();
    f.error("special permission bits");
    fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
    f.template("password=never-show-this");
    assert!(
        !f.error("template looks like it contains credentials or a private key")
            .contains("never-show-this")
    );
    fs::write(
        f.repo.join("dort.toml"),
        DECLARATION.replace("templates/settings", ".ssh/config"),
    )
    .unwrap();
    f.error("sensitive path");
    fs::remove_dir_all(f.repo.join("templates")).unwrap();
    symlink(&f.home.host.home, f.repo.join("templates")).unwrap();
    f.manifest("");
    f.error("Cannot inspect template source safely");
}

#[test]
fn secret_sources_block_path_overlap_and_aliases_including_inactive_overrides() {
    let f = Fixture::new();
    f.template("not recognizable by a keyword");
    for secret_source in [
        "templates/settings",
        "templates",
        "templates/settings/nested",
    ] {
        f.manifest(&format!(
            r#"
[profiles]
available = ["work"]
[[files]]
id = "private"
mode = "secret"
source = "otherwise-unrelated"
profiles = ["work"]
target = "~/private-settings"
overrides = {{ macos = "{secret_source}" }}
"#
        ));
        f.error("overlaps a declared secret source");
    }
    symlink("templates/settings", f.repo.join("alias")).unwrap();
    f.manifest(
        r#"
[[files]]
id = "private"
mode = "secret"
source = "alias"
target = "~/private-settings"
"#,
    );
    f.error("Cannot rule out a secret source alias");
}

fn inline(template: &str, extra: &str) -> String {
    let declaration = DECLARATION.replace(
        "source = \"templates/settings\"",
        &format!("template = {}", toml::Value::String(template.into())),
    );
    format!("{declaration}{extra}")
}

#[test]
fn inline_template_needs_no_source_and_uses_the_same_render_rules() {
    let f = Fixture::new();
    let save = |template: &str, extra: &str| {
        fs::write(f.repo.join("dort.toml"), inline(template, extra)).unwrap()
    };
    save(
        "[{{ z }}]\n{{ a }}{{\tz }}\n",
        "inputs = { a = '', z = ' x ' }",
    );
    let preview = f.preview().unwrap();
    assert_eq!(preview.source, None);
    assert_eq!(preview.rendered, "[ x ]\n x \n");
    let plan = planner::plan(planner::observe(&f.home.host, &f.repo, &[], Request::Apply).unwrap());
    assert!(!plan.has_blockers() && plan.files[0].effects.is_empty());
    assert!(plan.inputs.files[0].source.is_none());

    for (template, extra, error) in [
        ("{{ env.HOME }}", "", "Use substitutions, conditions"),
        (
            "{{ missing }}",
            "",
            "These template inputs have no values: missing",
        ),
        (
            "password=never-show",
            "",
            "template looks like it contains credentials or a private key",
        ),
        (
            "{{ v }}",
            "inputs = { v = 'Bearer never-show' }",
            "template input may contain credentials or a private key",
        ),
        (
            "{{ key }} = never-show",
            "inputs = { key = 'password' }",
            "generated text may contain credentials or a private key",
        ),
    ] {
        save(template, extra);
        assert!(!f.error(error).contains("never-show"));
    }
    let large_value = "é".repeat(8 * 1024);
    save(&"é".repeat(32 * 1024), "");
    assert_eq!(f.preview().unwrap().rendered.len(), 64 * 1024);
    save(&"é".repeat(32 * 1024 + 1), "");
    f.error("template is larger than 64 KiB");
    save("{{ v }}", &format!("inputs = {{ v = '{large_value}x' }}"));
    f.error("exceeds 16 KiB");
    save(
        &"{{ v }}".repeat(8),
        &format!("inputs = {{ v = '{large_value}' }}"),
    );
    assert_eq!(f.preview().unwrap().rendered.len(), 128 * 1024);
    save(
        &"{{ v }}".repeat(9),
        &format!("inputs = {{ v = '{large_value}' }}"),
    );
    f.error("generated text is larger than 128 KiB");
}

#[test]
fn inline_template_and_repository_source_are_distinct_persisted_forms() {
    for invalid in [
        inline("hello", "source = 'file'"),
        inline("hello", "overrides = { linux = 'file' }"),
        inline("hello", "").replace(r#"mode = "template""#, r#"mode = "link""#),
        inline("hello", "").replace(r#"mode = "template""#, r#"mode = "secret""#),
        DECLARATION.replace("source = \"templates/settings\"", ""),
        DECLARATION.replace("templates/settings", ""),
    ] {
        assert!(Manifest::parse(&invalid).is_err(), "{invalid}");
    }
    for mode in ["link", "secret", "template"] {
        let parsed = Manifest::parse(
            &DECLARATION.replace(r#"mode = "template""#, &format!("mode = {mode:?}")),
        )
        .unwrap();
        let encoded = toml::to_string(&parsed).unwrap();
        assert!(encoded.contains("source = \"templates/settings\""));
        assert!(!encoded.contains("template ="));
        assert_eq!(Manifest::parse(&encoded).unwrap().files, parsed.files);
    }
}

#[test]
fn add_generated_template_after_existing_file_mappings() {
    use dort_core::{
        local::RepositoryRegistry,
        manifest_edit::{Change, FileChange, Preview as EditPreview},
        state::WriterLock,
    };
    let f = Fixture::new();
    RepositoryRegistry::register(
        &f.home.host,
        &WriterLock::acquire(&f.home.host).unwrap(),
        &f.repo,
    )
    .unwrap();
    let path = f.repo.join("dort.toml");
    let original = r#"schema = 1

[profiles]
available = ["work"]

[[files]]
id = "shell"
mode = "link"
source = "files/shell"
target = "~/.shell"
overrides = { linux = "files/shell-linux" }

[[files]]
id = "editor"
mode = "link"
source = "files/editor"
target = "~/.editor"
"#;
    fs::write(&path, original).unwrap();
    let mapping = Manifest::parse(&inline("theme={{ theme }}", "inputs = { theme = 'dark' }"))
        .unwrap()
        .files
        .remove(0);
    let edit = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::File(Box::new(FileChange {
            before: None,
            mapping: dort_core::model::ManagedFile {
                target: f
                    .home
                    .host
                    .target_path(&mapping.target, Some(&f.repo))
                    .unwrap(),
                ..mapping.clone()
            },
        })),
    )
    .unwrap();
    assert_eq!(edit.generated().unwrap().rendered, "theme=dark");
    edit.approve().execute(&f.home.host).unwrap();
    let mut expected = Manifest::parse(original).unwrap().files;
    expected.push(mapping);
    assert_eq!(
        Manifest::parse(&fs::read_to_string(path).unwrap())
            .unwrap()
            .files,
        expected
    );
}

#[test]
fn saving_a_template_file_mapping_reviews_the_file_and_blocks_when_it_changes() {
    use dort_core::{
        local::RepositoryRegistry,
        manifest_edit::{Change, FileChange, Preview as EditPreview},
        model::{FileMode, ManagedFile},
        state::WriterLock,
    };
    let f = Fixture::new();
    RepositoryRegistry::register(
        &f.home.host,
        &WriterLock::acquire(&f.home.host).unwrap(),
        &f.repo,
    )
    .unwrap();
    let path = f.repo.join("dort.toml");
    let original = fs::read_to_string(&path).unwrap();
    let source = f.repo.join("templates/prefs.jinja");
    let text = "theme={{ theme }}\n";
    fs::write(&source, text).unwrap();
    let mapping = ManagedFile {
        id: "prefs".into(),
        source: Some("templates/prefs.jinja".into()),
        template: None,
        target: "~/.prefs".into(),
        mode: FileMode::Template,
        profiles: dort_core::model::base_profiles(),
        requires: vec![],
        overrides: Default::default(),
        inputs: [("theme".to_string(), "dark".to_string())].into(),
        syntax: None,
        host_inputs: None,
        local_inputs: None,
        permissions: None,
    };
    let change = || {
        Change::File(Box::new(FileChange {
            before: None,
            mapping: mapping.clone(),
        }))
    };

    let edit = EditPreview::prepare(&f.home.host, &f.repo, &change()).unwrap();
    let preview = edit.generated().expect("rendered from the template file");
    assert_eq!(preview.source.as_deref(), Some(source.as_path()));
    assert_eq!(preview.rendered, "theme=dark\n");
    assert!(
        edit.human().contains("templates/prefs.jinja"),
        "{}",
        edit.human()
    );
    assert!(edit.human().contains("Dort writes dort.toml only"));

    fs::write(&source, "theme=changed\n").unwrap();
    let error = edit
        .approve()
        .execute(&f.home.host)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("template file changed"),
        "{error:?} must name the changed template file"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    fs::write(&source, text).unwrap();
    let edit = EditPreview::prepare(&f.home.host, &f.repo, &change()).unwrap();
    fs::remove_file(&source).unwrap();
    let error = edit
        .approve()
        .execute(&f.home.host)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("template file changed"),
        "{error:?} must name the removed template file"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    fs::write(&source, text).unwrap();
    let edit = EditPreview::prepare(&f.home.host, &f.repo, &change()).unwrap();
    edit.approve().execute(&f.home.host).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(
        saved.contains("source = \"templates/prefs.jinja\""),
        "{saved}"
    );
    assert!(!saved.contains("template ="), "{saved}");
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
    assert!(!f.home.host.home.join(".prefs").exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
}

#[test]
fn generated_edit_previews_the_replacement_and_preserves_other_declarations() {
    use dort_core::{
        local::RepositoryRegistry,
        manifest_edit::{Change, FileChange, Preview as EditPreview},
        state::WriterLock,
    };
    let f = Fixture::new();
    RepositoryRegistry::register(
        &f.home.host,
        &WriterLock::acquire(&f.home.host).unwrap(),
        &f.repo,
    )
    .unwrap();
    let path = f.repo.join("dort.toml");
    let original = inline(
        "theme={{ theme }}",
        r#"
profiles = ["work"]
requires = ["editor"]
permissions = "0600"
[files.inputs]
theme = "dark"

[profiles]
available = ["work"]

# Keep this note.
[[tools]]
id = "editor"
install = { provider = "brew", package = "editor" }
"#,
    );
    fs::write(&path, &original).unwrap();
    let destination = f.preview().unwrap().destination;
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, "existing HOME file").unwrap();
    let before = Manifest::parse(&original).unwrap().files.remove(0);
    let mut mapping = before.clone();
    mapping.template = Some("new text\r\n  ".into());
    mapping.inputs.clear();
    let edit = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::File(Box::new(FileChange {
            before: Some(before),
            mapping: mapping.clone(),
        })),
    )
    .unwrap();
    let reviewed = edit.generated().unwrap().rendered.clone();
    assert_eq!(reviewed, "new text\r\n  ");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let backup = edit.approve().execute(&f.home.host).unwrap().unwrap();
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
    let stored = fs::read_to_string(path).unwrap();
    assert!(stored.contains("# Keep this note."));
    let manifest = Manifest::parse(&stored).unwrap();
    assert_eq!(manifest.files, [mapping]);
    assert_eq!(manifest.tools[0].id, "editor");
    assert!(!stored.contains("[files.inputs]"));
    assert_eq!(f.preview().unwrap().rendered, reviewed);
    assert_eq!(
        fs::read_to_string(destination).unwrap(),
        "existing HOME file"
    );
}

#[test]
fn editing_legacy_recipe_writes_only_template_and_preserves_comments() {
    use dort_core::{
        local::RepositoryRegistry,
        manifest_edit::{Change, FileChange, Preview as EditPreview},
        state::WriterLock,
    };
    let f = Fixture::new();
    RepositoryRegistry::register(
        &f.home.host,
        &WriterLock::acquire(&f.home.host).unwrap(),
        &f.repo,
    )
    .unwrap();
    let path = f.repo.join("dort.toml");
    let original = inline("theme={{ theme }}", "inputs = { theme = 'dark' }")
        .replacen("\ntemplate =", "\n# Template note\nrecipe =", 1)
        .replacen("\ntarget =", " # Keep inline\ntarget =", 1);
    fs::write(&path, &original).unwrap();
    assert_eq!(f.preview().unwrap().rendered, "theme=dark");
    assert!(
        Manifest::parse(&original.replace("\ninputs =", "\ntemplate = 'duplicate'\ninputs ="))
            .is_err()
    );
    let before = Manifest::parse(&original).unwrap().files.remove(0);
    for content in ["theme={{ theme }}", "new={{ theme }}"] {
        fs::write(&path, &original).unwrap();
        let mut mapping = before.clone();
        mapping.inputs.insert("theme".into(), "light".into());
        mapping.template = Some(content.into());
        EditPreview::prepare(
            &f.home.host,
            &f.repo,
            &Change::File(Box::new(FileChange {
                before: Some(before.clone()),
                mapping: mapping.clone(),
            })),
        )
        .unwrap()
        .approve()
        .execute(&f.home.host)
        .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("# Template note\ntemplate ="), "{saved}");
        assert!(saved.contains(" # Keep inline"), "{saved}");
        assert!(!saved.contains("\nrecipe ="), "{saved}");
        assert!(!saved.contains("\nsyntax ="), "{saved}");
        assert_eq!(Manifest::parse(&saved).unwrap().files, [mapping]);
        assert_eq!(
            f.preview().unwrap().rendered,
            content.replace("{{ theme }}", "light")
        );
    }
}

#[test]
fn jinja_uses_explicit_namespaces_and_reports_values_and_provenance() {
    use dort_core::generated::{HostInput, InputProvenance, ResolvedInput, input_names_for};
    let f = Fixture::new();
    f.manifest(
        r#"
inputs = { title = "míxed <&>", host = "manifest host", spare = "unused" }
"#,
    );
    let text = concat!(
        "{% if host.os == 'linux' and host.user is defined %}",
        "{% for item in [inputs.title, host.arch, inputs.host] %}",
        "{{ loop.index }}={{ item }};{% endfor %}",
        "{% endif %}\n",
    );
    f.template(text);
    let p = f.preview().unwrap();
    assert_eq!(p.rendered, "1=míxed <&>;2=x86_64;3=manifest host;\n");
    assert_eq!(p.resolved_inputs.len(), 9);
    assert_eq!(
        p.resolved_inputs["host.os"],
        ResolvedInput {
            value: "linux".into(),
            provenance: InputProvenance::Host(HostInput::Os),
        }
    );
    assert_eq!(
        p.resolved_inputs["inputs.spare"],
        ResolvedInput {
            value: "unused".into(),
            provenance: InputProvenance::Manifest,
        }
    );
    assert_eq!(
        input_names_for("settings", text).unwrap(),
        [
            "host.arch",
            "host.os",
            "host.user",
            "inputs.host",
            "inputs.title"
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    );
    assert_eq!(
        serde_json::to_value(&p).unwrap()["resolved_inputs"]["host.os"],
        serde_json::json!({
            "value": "linux", "provenance": { "host": "os" }
        })
    );
}

#[test]
fn bare_names_and_the_inputs_namespace_read_the_same_manifest_value() {
    let f = Fixture::new();
    f.manifest("inputs = { theme = 'dark' }\n");
    f.template("{{ theme }}|{{ inputs.theme }}\r\n{# a comment #}\n");
    let p = f.preview().unwrap();
    assert_eq!(p.rendered, "dark|dark\r\n\n");
    assert_eq!(p.resolved_inputs["inputs.theme"].value, "dark");
    assert_eq!(p.resolved_inputs.len(), 7);

    for (text, expected) in [
        ("{{ host.name }}", "Check the names the template uses"),
        (
            "{{ local.theme }}",
            "These local inputs are not declared: theme",
        ),
        (
            "{{ undeclared }}",
            "These template inputs have no values: undeclared",
        ),
        (
            "{{ inputs.absent }}",
            "These template inputs have no values: absent",
        ),
        ("{{ inputs['theme'] }}", "Use substitutions, conditions"),
        (
            "{% include 'do-not-echo' %}",
            "Use substitutions, conditions",
        ),
    ] {
        f.template(text);
        assert!(!f.error(expected).contains("do-not-echo"), "{text}");
    }

    f.template(
        "{% if host.name is defined or local.theme is defined %}wrong{% endif %}{{ inputs.theme }}",
    );
    assert_eq!(f.preview().unwrap().rendered, "dark");
    f.template("{{ host.os }}/{{ host.arch }}");
    assert_eq!(f.preview().unwrap().rendered, "linux/x86_64");
}

#[test]
fn s390x_host_arch_renders_and_selects_template_text() {
    let mut f = Fixture::new();
    f.home.host.architecture = dort_core::platform::Architecture::S390x;
    f.template("{{ host.arch }}{% if host.arch == 's390x' %} on IBM Z{% endif %}\n");
    assert_eq!(f.preview().unwrap().rendered, "s390x on IBM Z\n");
}

#[test]
fn text_that_looked_literal_now_follows_jinja_rules() {
    let f = Fixture::new();
    f.manifest("inputs = { name = 'kept', true = 'as a value' }\n");
    f.template("{{ name }} {{ true }} {{ inputs.true }}\n");
    assert_eq!(f.preview().unwrap().rendered, "kept True as a value\n");
    f.template("{% if name == 'kept' %}looks like a tag{% endif %}\n");
    assert_eq!(f.preview().unwrap().rendered, "looks like a tag\n");
    f.template("{# text with a comment marker #}\n");
    assert_eq!(f.preview().unwrap().rendered, "\n");
    f.template("{{ host }}");
    f.error("group of values without choosing one");
}

#[test]
fn host_identity_uses_the_os_and_paths_use_resolved_dort_directories() {
    use dort_core::context::HostContext;
    use std::process::Command;
    const CHILD: &str = "DORT_HOST_IDENTITY_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "host_identity_uses_the_os_and_paths_use_resolved_dort_directories",
            ])
            .env(CHILD, "1")
            .env("USER", "forged-user")
            .env("LOGNAME", "forged-logname")
            .env("HOSTNAME", "forged-hostname")
            .env("ComputerName", "forged-computer-name")
            .env("HOME", "/never-use-this-home")
            .env("XDG_CONFIG_HOME", "/never-use-this-config")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        return;
    }
    let f = Fixture::new();
    f.manifest("syntax = 'jinja'\n");
    f.template("{{ host.user }}\n{{ host.hostname }}\n{{ host.home }}\n{{ host.config_home }}\n");
    let command = |name, args: &[&str]| {
        let output = Command::new(name).args(args).output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let account = command("id", &["-un"]);
    let hostname = command("hostname", &[]);
    for config_home in [None, Some(f.home.host.home.join("xdg-config"))] {
        let host = HostContext::new(
            f.home.host.home.clone(),
            config_home.clone(),
            None,
            f.home.host.platform,
            f.home.host.architecture,
        )
        .unwrap();
        let p = Preview::prepare(&host, &f.repo, "settings").unwrap();
        let expected_config_home = config_home.unwrap_or_else(|| host.home.join(".config"));
        assert_eq!(
            p.rendered,
            format!(
                "{account}{hostname}{}\n{}\n",
                host.home.display(),
                expected_config_home.display()
            )
        );
    }
}

#[test]
fn unavailable_host_input_names_the_field_and_next_action() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let mut f = Fixture::new();
    f.home.host.config_dir = f
        .home
        .host
        .home
        .join(OsStr::from_bytes(b"private-marker\xff"))
        .join("dort");
    f.manifest("syntax = 'jinja'\n");
    f.template("{{ host.config_home }}");
    assert!(
        !f.error("Cannot read host.config_home as text. Use a UTF-8 directory path.")
            .contains("private-marker")
    );
    f.manifest("");
    f.template("literal without host inputs");
    assert!(f.preview().is_ok());
}

#[test]
fn host_values_list_all_six_in_display_order_and_name_what_is_unreadable() {
    use dort_core::generated::{HostValueText, host_values};
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let mut f = Fixture::new();
    let values = host_values(&f.home.host);
    let names: Vec<_> = values.iter().map(|value| value.input.qualified()).collect();
    assert_eq!(
        names,
        [
            "host.os",
            "host.arch",
            "host.user",
            "host.hostname",
            "host.home",
            "host.config_home"
        ]
    );
    assert!(
        values
            .iter()
            .all(|value| matches!(&value.text, HostValueText::Value(text) if !text.is_empty())),
        "{values:?}"
    );
    assert_eq!(
        values[5].text,
        HostValueText::Value(
            f.home
                .host
                .config_dir
                .parent()
                .unwrap()
                .display()
                .to_string()
        )
    );
    f.home.host.config_dir = f
        .home
        .host
        .home
        .join(OsStr::from_bytes(b"private-marker\xff"))
        .join("dort");
    let values = host_values(&f.home.host);
    assert_eq!(values.len(), 6);
    match &values[5].text {
        HostValueText::Unreadable(reason) => {
            assert!(reason.contains("Use a UTF-8 directory path"), "{reason}");
            assert!(!reason.contains("private-marker"), "{reason}");
        }
        other => panic!("expected a reason, got {other:?}"),
    }
    assert!(matches!(values[0].text, HostValueText::Value(_)));
}

#[test]
fn template_options_are_strictly_scoped() {
    let f = Fixture::new();
    f.manifest("inputs = { value = ['a'] }");
    f.error("Check inputs and local_inputs");
    f.manifest("inputs = { 'a-b' = 'x' }");
    f.error("invalid input name");
    // The older syntax and host_inputs keys are accepted and ignored everywhere.
    for options in [
        "syntax = 'other'",
        "syntax = 'literal'",
        "syntax = 'jinja'",
        "host_inputs = ['os']",
        "host_inputs = ['env']",
        "host_inputs = []",
        "host_inputs = ['os','os']",
    ] {
        f.manifest(options);
        f.template("plain text");
        assert_eq!(f.preview().unwrap().rendered, "plain text");
    }
    for mode in ["link", "secret"] {
        let text = DECLARATION
            .replace("\"template\"", &format!("\"{mode}\""))
            .replace(
                "target =",
                "syntax = 'jinja'\nhost_inputs = ['os']\ntarget =",
            );
        assert!(Manifest::parse(&text).is_ok(), "{mode}");
    }
}

#[test]
fn jinja_uses_the_same_source_value_and_output_limits() {
    let f = Fixture::new();
    f.manifest("");
    f.template("x".repeat(64 * 1024 + 1));
    f.error("exceeds 64 KiB");
    let value = "x".repeat(16 * 1024);
    f.manifest(&format!("inputs = {{ v = '{value}x' }}\n"));
    f.error("exceeds 16 KiB");
    f.manifest(&format!("inputs = {{ v = '{value}' }}\n"));
    f.template("{{ inputs.v }}".repeat(8));
    assert_eq!(f.preview().unwrap().rendered.len(), 128 * 1024);
    f.template("{{ inputs.v }}".repeat(9));
    f.error("generated text is larger than 128 KiB");
}

#[test]
fn an_edit_keeps_the_older_syntax_key_and_never_writes_one() {
    use dort_core::{
        generated::{HostInput, InputProvenance},
        local::RepositoryRegistry,
        manifest_edit::{Change, FileChange, Preview as EditPreview},
        state::WriterLock,
    };
    let f = Fixture::new();
    RepositoryRegistry::register(
        &f.home.host,
        &WriterLock::acquire(&f.home.host).unwrap(),
        &f.repo,
    )
    .unwrap();
    let original = inline("theme={{ theme }}", "inputs = { theme = 'dark' }");
    let path = f.repo.join("dort.toml");
    fs::write(&path, &original).unwrap();
    let before = Manifest::parse(&original).unwrap().files.remove(0);
    let mut mapping = before.clone();
    mapping.template = Some("{{ host.os }} theme={{ inputs.theme }} {{ theme }}".into());
    mapping.inputs.insert("theme".into(), "light".into());
    let edit = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::File(Box::new(FileChange {
            before: Some(before),
            mapping: mapping.clone(),
        })),
    )
    .unwrap();
    let p = edit.generated().unwrap();
    assert_eq!(p.rendered, "linux theme=light light");
    assert_eq!(
        p.resolved_inputs["host.os"].provenance,
        InputProvenance::Host(HostInput::Os)
    );
    assert_eq!(p.resolved_inputs["inputs.theme"].value, "light");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    edit.approve().execute(&f.home.host).unwrap();
    let stored = fs::read_to_string(&path).unwrap();
    assert!(!stored.contains("syntax"), "{stored}");
    assert_eq!(Manifest::parse(&stored).unwrap().files, [mapping]);
    assert_eq!(f.preview().unwrap().rendered, "linux theme=light light");

    // An older manifest may keep both keys. Dort accepts them and leaves the lines alone.
    let kept = stored.replace(
        "\ntarget =",
        "\nsyntax = \"jinja\"\nhost_inputs = [\"os\"]\ntarget =",
    );
    fs::write(&path, &kept).unwrap();
    let before = Manifest::parse(&kept).unwrap().files.remove(0);
    let mut mapping = before.clone();
    mapping.template = Some("theme={{ theme }}".into());
    let edit = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::File(Box::new(FileChange {
            before: Some(before),
            mapping: mapping.clone(),
        })),
    )
    .unwrap();
    assert_eq!(edit.generated().unwrap().rendered, "theme=light");
    edit.approve().execute(&f.home.host).unwrap();
    let stored = fs::read_to_string(path).unwrap();
    assert!(stored.contains("\nsyntax = \"jinja\""), "{stored}");
    assert!(stored.contains("\nhost_inputs = [\"os\"]"), "{stored}");
    assert_eq!(Manifest::parse(&stored).unwrap().files, [mapping]);
}

#[test]
fn every_host_value_is_available_without_a_manifest_key() {
    use dort_core::generated::{HostInput, InputProvenance};
    let f = Fixture::new();
    f.manifest("");
    f.template(concat!(
        "{{ host.os }}\n{{ host.arch }}\n{{ host.user }}\n",
        "{{ host.hostname }}\n{{ host.home }}\n{{ host.config_home }}\n",
    ));
    let p = f.preview().unwrap();
    let lines: Vec<&str> = p.rendered.lines().collect();
    assert_eq!(lines.len(), 6, "{:?}", p.rendered);
    assert_eq!(lines[0], f.home.host.platform.as_str());
    assert_eq!(lines[1], f.home.host.architecture.as_str());
    assert!(!lines[2].is_empty() && !lines[3].is_empty());
    assert_eq!(lines[4], f.home.host.home.to_str().unwrap());
    assert_eq!(
        lines[5],
        f.home.host.config_dir.parent().unwrap().to_str().unwrap()
    );
    for key in [
        "host.os",
        "host.arch",
        "host.user",
        "host.hostname",
        "host.home",
        "host.config_home",
    ] {
        assert!(p.resolved_inputs.contains_key(key), "{key}");
    }
    assert_eq!(
        p.resolved_inputs["host.home"].provenance,
        InputProvenance::Host(HostInput::Home)
    );
}

#[test]
fn an_older_manifest_keeps_host_inputs_without_surfacing_it() {
    let f = Fixture::new();
    let text = DECLARATION.replace("\"template\"", "\"link\"").replace(
        "target =",
        "syntax = 'jinja'\nhost_inputs = [\"os\"]\ntarget =",
    );
    let manifest = Manifest::parse(&text).unwrap();
    manifest.validate().unwrap();
    assert!(manifest.files[0].syntax.is_some());
    assert!(manifest.files[0].host_inputs.is_some());
    f.manifest("host_inputs = [\"os\"]\n");
    f.template("{{ host.os }}\n");
    assert_eq!(f.preview().unwrap().rendered, "linux\n");
}

#[test]
fn unreferenced_manifest_inputs_count_toward_the_context_limit() {
    let f = Fixture::new();
    let value = "x".repeat(16 * 1024);
    let mut extra = String::from("[files.inputs]\nwinner = 'visible'\n");
    for i in 0..15 {
        extra.push_str(&format!("unused_{i} = '{value}'\n"));
    }
    f.manifest(&extra);
    f.template("{{ winner }}");
    assert_eq!(f.preview().unwrap().rendered, "visible");
    extra.push_str(&format!("unused_15 = '{value}'\nextra = '{value}'\n"));
    f.manifest(&extra);
    f.error("inputs exceed a size limit");
}

/// A repository with one template-file mapping, one inline mapping and one link
/// mapping. `updates` render a Home file that already holds the deployed output.
fn removal_fixture() -> (Fixture, std::path::PathBuf, String) {
    use dort_core::{local::RepositoryRegistry, state::WriterLock};
    let f = Fixture::new();
    RepositoryRegistry::register(
        &f.home.host,
        &WriterLock::acquire(&f.home.host).unwrap(),
        &f.repo,
    )
    .unwrap();
    let original = r#"schema = 1

[[files]]
id = "settings"
mode = "template"
source = "templates/settings"
target = "~/.config/editor/settings"

[[files]]
id = "prompt"
mode = "template"
template = "prompt={{ host.os }}"
target = "~/.prompt"

[[files]]
id = "shell"
mode = "link"
source = "files/shell"
target = "~/.shell"
"#
    .to_owned();
    fs::write(f.repo.join("dort.toml"), &original).unwrap();
    f.template("theme=dark\n");
    let destination = f.home.host.home.join(".config/editor/settings");
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, "deployed bytes\n").unwrap();
    (f, destination, original)
}

#[test]
fn deleting_a_generated_mapping_writes_only_the_manifest_and_keeps_both_files() {
    use dort_core::manifest_edit::{Change, Preview as EditPreview};
    let (f, destination, original) = removal_fixture();
    let path = f.repo.join("dort.toml");
    let preview = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::DeleteFile {
            id: "settings".into(),
        },
    )
    .unwrap();
    let removal = preview.removal().expect("removal facts");
    assert_eq!(removal.id, "settings");
    assert_eq!(removal.destination, destination);
    assert_eq!(
        removal.template.as_deref(),
        Some(std::path::Path::new("templates/settings"))
    );
    let review = preview.human();
    assert!(
        review.contains("The Home file and the template file stay in place."),
        "{review}"
    );
    assert!(
        review.contains("adding the same mapping again finds it"),
        "{review}"
    );

    let backup = preview
        .approve()
        .execute(&f.home.host)
        .unwrap()
        .expect("a deletion is a manifest change");
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    let saved = fs::read_to_string(&path).unwrap();
    let saved_manifest = Manifest::parse(&saved).unwrap();
    assert_eq!(
        saved_manifest
            .files
            .iter()
            .map(|file| file.id.as_str())
            .collect::<Vec<_>>(),
        ["prompt", "shell"]
    );
    assert!(!saved.contains("id = \"settings\""), "{saved}");
    assert_eq!(fs::read(&destination).unwrap(), b"deployed bytes\n");
    assert_eq!(
        fs::read(f.repo.join("templates/settings")).unwrap(),
        b"theme=dark\n"
    );
}

#[test]
fn cancelled_generated_deletion_writes_nothing() {
    use dort_core::manifest_edit::{Change, Preview as EditPreview};
    let (f, destination, original) = removal_fixture();
    let preview = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::DeleteFile {
            id: "prompt".into(),
        },
    )
    .unwrap();
    assert!(
        preview
            .removal()
            .is_some_and(|facts| facts.template.is_none())
    );
    drop(preview);
    assert_eq!(
        fs::read_to_string(f.repo.join("dort.toml")).unwrap(),
        original
    );
    assert_eq!(fs::read(&destination).unwrap(), b"deployed bytes\n");
    let edits = f.home.host.state_dir.join("manifest-edits");
    assert!(!edits.exists(), "{edits:?} must stay absent");
}

#[test]
fn deleting_a_link_mapping_or_a_missing_mapping_is_refused() {
    use dort_core::manifest_edit::{Change, Preview as EditPreview};
    let (f, _, original) = removal_fixture();
    for (id, expected) in [
        ("shell", "mode = \"template\" mappings only"),
        ("absent", "no longer exists"),
    ] {
        let error = match EditPreview::prepare(
            &f.home.host,
            &f.repo,
            &Change::DeleteFile { id: id.into() },
        ) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("{id} must be refused"),
        };
        assert!(error.contains(expected), "{error:?} lacks {expected:?}");
    }
    assert_eq!(
        fs::read_to_string(f.repo.join("dort.toml")).unwrap(),
        original
    );
}

#[test]
fn deleting_a_generated_mapping_refuses_an_unregistered_repository() {
    use dort_core::manifest_edit::{Change, Preview as EditPreview};
    let (f, _, original) = removal_fixture();
    let other = f.home.repository("other");
    fs::write(other.join("dort.toml"), &original).unwrap();
    let error = match EditPreview::prepare(
        &f.home.host,
        &other,
        &Change::DeleteFile {
            id: "settings".into(),
        },
    ) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("an unregistered repository must be refused"),
    };
    assert!(error.contains("registered repository"), "{error:?}");
    assert_eq!(
        fs::read_to_string(other.join("dort.toml")).unwrap(),
        original
    );
}

#[test]
fn deleting_a_generated_mapping_refuses_a_manifest_changed_after_review() {
    use dort_core::manifest_edit::{Change, Preview as EditPreview};
    let (f, destination, original) = removal_fixture();
    let path = f.repo.join("dort.toml");
    let preview = EditPreview::prepare(
        &f.home.host,
        &f.repo,
        &Change::DeleteFile {
            id: "settings".into(),
        },
    )
    .unwrap();
    let edited = original.replace("prompt={{ host.os }}", "prompt=changed");
    fs::write(&path, &edited).unwrap();
    let error = preview
        .approve()
        .execute(&f.home.host)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Manifest changed"), "{error:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    assert_eq!(fs::read(&destination).unwrap(), b"deployed bytes\n");
}
