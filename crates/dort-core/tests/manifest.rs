mod support;
use dort_core::{
    Error, Manifest,
    context::HostContext,
    platform::{Architecture, Platform},
};

const TOOL: &str = r#"
[[tools]]
id = "node"
[tools.install]
provider = "brew"
 package = "node"
 version = "latest"
"#;
const FILE: &str = r#"
[[files]]
id = "shell"
source = "files/zshrc"
target = "~/.zshrc"
mode = "link"
"#;

fn invalid(body: &str, expected: &str) {
    let error = Manifest::parse(body).unwrap_err().to_string();
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

#[test]
fn syntax_error_inside_secret_value_reports_only_the_line() {
    let secret = "PRIVATE_SECRET_VALUE_9f3c";
    let body =
        format!("schema = 1\n[[secrets]]\nid = \"credential\"\ntarget = \"~/.config/{secret}\n");
    let error = Manifest::parse(&body).unwrap_err().to_string();
    assert!(
        error.contains("Invalid TOML near line 4."),
        "expected the error line, got {error}"
    );
    assert!(!error.contains(secret));
}

#[test]
fn minimal_manifest_defaults_to_base() {
    let m = Manifest::parse("schema=1").unwrap();
    let fixture = support::TestHome::new();
    assert_eq!(
        m.active_profiles(&fixture.host, &[])
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        ["base"]
    );
}

#[test]
fn versioned_example_is_valid_on_both_platforms() {
    let manifest = Manifest::parse(include_str!("../examples/dort.toml")).unwrap();
    for platform in [Platform::Macos, Platform::Linux] {
        let host = HostContext::new(
            "/home/example".into(),
            None,
            None,
            platform,
            Architecture::Aarch64,
        )
        .unwrap();
        manifest
            .validate_for_host(&host, &["dev".into()], None)
            .unwrap();
    }
}

#[test]
fn strict_schema_and_nested_fields() {
    invalid("schema=2", "Configuration version 2 is not supported");
    invalid("schema=1\nsurprise=true", "Invalid TOML");
    invalid("schema=1\n[profiles]\nunknown=[]", "Invalid TOML");
    invalid(
        &format!("schema=1\n{TOOL}").replace("version = \"latest\"", "command = \"anything\""),
        "Invalid TOML",
    );
    invalid(
        &format!("schema=1\n{FILE}").replace("mode = \"link\"", "mode = \"execute\""),
        "Invalid TOML",
    );
    invalid(
        &format!("schema=1\n{FILE}\n[files.overrides]\nwindows=\"other\""),
        "Invalid TOML",
    );
}

#[test]
fn older_tool_binary_key_is_accepted_and_omitted_when_written() {
    let manifest = Manifest::parse(
        "schema=1\n[[tools]]\nid='node'\nbinary='node'\n[tools.install]\nprovider='brew'\npackage='node'\n",
    )
    .unwrap();
    assert!(manifest.tools[0].binary.is_some());
    let saved = toml::to_string(&manifest).unwrap();
    assert!(!saved.contains("binary"), "{saved}");
}

#[test]
fn duplicate_ids_are_rejected_but_tool_and_file_namespaces_are_distinct() {
    invalid(&format!("schema=1\n{TOOL}{TOOL}"), "duplicate tool IDs");
    invalid(&format!("schema=1\n{FILE}{FILE}"), "duplicate file IDs");
    Manifest::parse(&format!("schema=1\n{TOOL}{FILE}").replace("id = \"shell\"", "id = \"node\""))
        .unwrap();
}

#[test]
fn unknown_empty_and_duplicate_profiles_are_rejected() {
    invalid(
        &format!("schema=1\n{FILE}")
            .replace("mode = \"link\"", "mode = \"link\"\nprofiles=[\"dev\"]"),
        "unknown profile dev",
    );
    invalid(
        &format!("schema=1\n{FILE}").replace("mode = \"link\"", "mode = \"link\"\nprofiles=[]"),
        "profiles cannot be empty",
    );
    invalid(
        "schema=1\n[profiles]\navailable=[\"dev\", \"dev\"]",
        "duplicate available profiles",
    );
    invalid(
        "schema=1\n[profiles]\ndefault=[\"dev\"]",
        "unknown profile dev",
    );
}

#[test]
fn profile_union_is_deterministic_and_base_cannot_be_disabled() {
    let m = Manifest::parse(
        r#"schema=1
[profiles]
available=["work","dev","linux"]
default=["dev"]
[profiles.platform]
linux=["linux"]
"#,
    )
    .unwrap();
    let fixture = support::TestHome::new();
    let active = m.active_profiles(&fixture.host, &["work".into()]).unwrap();
    assert_eq!(
        active.into_iter().collect::<Vec<_>>(),
        ["base", "dev", "linux", "work"]
    );
    assert!(m.active_profiles(&fixture.host, &["typo".into()]).is_err());
}

#[test]
fn dependencies_must_exist_and_be_acyclic() {
    invalid(
        &format!("schema=1\n{FILE}").replace(
            "mode = \"link\"",
            "mode = \"link\"\nrequires=[\"starship\"]",
        ),
        "unknown required tool starship",
    );
    invalid(
        &format!("schema=1\n{TOOL}").replace("id = \"node\"", "id = \"node\"\nrequires=[\"node\"]"),
        "circular requirements",
    );
}

#[test]
fn npm_runtime_is_local_and_legacy_reference_does_not_add_dependencies() {
    let npm = r#"
[[tools]]
id="pi"
[tools.install]
provider="npm"
package="@scope/cli"
version="1.2.3"
runtime_tool="missing"
"#;
    let fixture = support::TestHome::new();
    let without_declared_node = Manifest::parse(&format!("schema=1\n{npm}")).unwrap();
    let active = without_declared_node
        .active_profiles(&fixture.host, &[])
        .unwrap();
    assert_eq!(
        without_declared_node
            .dependency_order(Platform::Linux, &active)
            .unwrap(),
        ["pi"]
    );
    let both = format!("schema=1\n{TOOL}{npm}")
        .replace("id = \"node\"", "id = \"node\"\nrequires=[\"pi\"]");
    let m = Manifest::parse(&both).unwrap();
    assert_eq!(
        m.dependency_order(Platform::Linux, &active).unwrap(),
        ["pi", "node"]
    );
    invalid(
        &both.replace("id=\"pi\"", "id=\"pi\"\nrequires=[\"node\"]"),
        "circular requirements",
    );
}

#[test]
fn inactive_dependencies_block_selection_but_tools_work_on_all_hosts() {
    let text = format!("schema=1\n[profiles]\navailable=[\"dev\"]\n{TOOL}{FILE}")
        .replace("id = \"node\"", "id = \"node\"\nprofiles=[\"dev\"]")
        .replace("mode = \"link\"", "mode = \"link\"\nrequires=[\"node\"]");
    let m = Manifest::parse(&text).unwrap();
    let fixture = support::TestHome::new();
    assert!(
        m.validate_for_host(&fixture.host, &[], None)
            .unwrap_err()
            .to_string()
            .contains("inactive")
    );
    m.validate_for_host(&fixture.host, &["dev".into()], None)
        .unwrap();
    let m = Manifest::parse(&format!("schema=1\n{TOOL}")).unwrap();
    for platform in [Platform::Macos, Platform::Linux] {
        let mut host = fixture.host.clone();
        host.platform = platform;
        m.validate_for_host(&host, &[], None).unwrap();
    }
}

#[test]
fn provider_policy_rejects_unenforceable_versions_and_injection() {
    let base = format!("schema=1\n{TOOL}");
    for version in ["24", "^24", "24.0.0"] {
        invalid(
            &base.replace("version = \"latest\"", &format!("version = {version:?}")),
            "this package manager cannot install that version rule",
        );
    }
    invalid(
        &base.replace("provider = \"brew\"", "provider = \"other\""),
        "Invalid TOML",
    );
    for package in ["--run-command", "node; touch /tmp/x"] {
        invalid(
            &base.replace("package = \"node\"", &format!("package = {package:?}")),
            "invalid provider package",
        );
    }
    assert!(Manifest::parse(&base.replace("provider = \"brew\"", "provider = \"npm\"")).is_ok());
}

#[test]
fn source_and_target_paths_and_permissions_are_validated() {
    for source in [
        "../zshrc",
        "/etc/zshrc",
        "files/../zshrc",
        "files/./zshrc",
        ".git/config",
        "dort.toml",
        "~/zshrc",
    ] {
        invalid(
            &format!("schema=1\n{FILE}").replace("files/zshrc", source),
            "Use a path inside the repository",
        );
    }
    for target in ["relative", "~/../outside", "~", "/"] {
        invalid(
            &format!("schema=1\n{FILE}").replace("~/.zshrc", target),
            "Use a full path or start it with ~/",
        );
    }
    invalid(
        &format!("schema=1\n{FILE}").replace(
            "mode = \"link\"",
            "mode = \"template\"\npermissions=\"0999\"",
        ),
        "four digits from 0 to 7, starting with 0",
    );
    invalid(
        &format!("schema=1\n{FILE}")
            .replace("mode = \"link\"", "mode = \"secret\"\npermissions=\"0644\""),
        "secret permissions",
    );
    invalid(
        &format!("schema=1\n{FILE}")
            .replace("mode = \"link\"", "mode = \"link\"\npermissions=\"0600\""),
        "not supported for link",
    );
}

#[test]
fn destination_diagnostics_preserve_order_for_ancestors_and_aliases() {
    let body = r#"schema=1
[[files]]
id = "z-child"
source = "files/z"
target = "~/.config/demo//z/"
mode = "link"
[[files]]
id = "different-component"
source = "files/demo-json"
target = "~/.config/demo.json"
mode = "link"
[[files]]
id = "a-child"
source = "files/a"
target = "~/.config/demo/a"
mode = "link"
[[files]]
id = "container"
source = "files/demo"
target = "~/.config/./demo"
mode = "link"
[[secrets]]
id = "credential"
target = "~/.config//demo/"
"#;
    let Error::Validation(issues) = Manifest::parse(body).unwrap_err() else {
        panic!("expected manifest validation errors");
    };
    assert_eq!(
        issues,
        [
            "The destination for \"container\" is not an allowed path. Use a full path or start it with ~/ and leave out '..'.",
            "conflicting destinations: z-child and container",
            "conflicting destinations: a-child and container",
            "Conflicting destinations: z-child and credential",
            "Conflicting destinations: a-child and credential",
            "Conflicting destinations: container and credential",
        ]
    );
}

#[test]
fn expanded_destination_reports_first_conflict_with_an_active_declaration() {
    let fixture = support::TestHome::new();
    let body = format!(
        r#"schema=1
[profiles]
available=["dev"]
[[files]]
id = "inactive"
source = "files/inactive"
target = "~/.config/demo/0"
mode = "link"
profiles = ["dev"]
[[files]]
id = "z-child"
source = "files/z"
target = "~/.config/demo//z/"
mode = "link"
[[files]]
id = "a-child"
source = "files/a"
target = "~/.config/demo/a"
mode = "link"
[[files]]
id = "container"
source = "files/demo"
target = "{}/.config/demo"
mode = "link"
"#,
        fixture.host.home.display()
    );
    let manifest = Manifest::parse(&body).unwrap();
    let Error::Invalid(issue) = manifest
        .validate_for_host(&fixture.host, &[], None)
        .unwrap_err()
    else {
        panic!("expected an expanded destination conflict");
    };
    assert_eq!(
        issue,
        "conflicting expanded destinations: z-child and container"
    );
}

#[test]
fn destinations_conflict_including_expanded_home_aliases() {
    let second = FILE.replace("\"shell\"", "\"other\"");
    invalid(
        &format!("schema=1\n{FILE}{second}"),
        "conflicting destinations",
    );
    let fixture = support::TestHome::new();
    let second = second.replace(
        "~/.zshrc",
        &fixture.host.home.join(".zshrc").display().to_string(),
    );
    let m = Manifest::parse(&format!("schema=1\n{FILE}{second}")).unwrap();
    assert!(
        m.validate_for_host(&fixture.host, &[], None)
            .unwrap_err()
            .to_string()
            .contains("expanded destinations")
    );
}
