mod support;

use dort_core::local::repair::Preview;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn reset_requires_a_fresh_review_and_preserves_invalid_utf8() {
    let f = support::TestHome::new();
    fs::create_dir_all(&f.host.config_dir).unwrap();
    fs::set_permissions(&f.host.config_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let path = f.host.local_config_path();
    fs::write(&path, b"schema = [").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let preview = Preview::prepare(&f.host).unwrap();
    let saved = preview.saved().to_owned();
    let replaced = b"[\xff]";
    fs::write(&path, replaced).unwrap();
    assert!(preview.approve().execute(&f.host).is_err());
    assert_eq!(fs::read(&path).unwrap(), replaced);
    assert!(!saved.exists());

    let preview = Preview::prepare(&f.host).unwrap();
    let saved = preview.approve().execute(&f.host).unwrap();
    assert_eq!(fs::read(&saved).unwrap(), replaced);
    assert!(dort_core::local::LocalConfig::load(&f.host).is_ok());

    fs::write(&path, b"schema = 2\nnew_setting = true").unwrap();
    assert!(Preview::prepare(&f.host).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"schema = 2\nnew_setting = true");
    assert_eq!(fs::read(saved).unwrap(), replaced);
}
