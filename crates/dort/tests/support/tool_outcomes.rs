use super::*;
fn artifacts(state_dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let db = rusqlite::Connection::open(state_dir.join("state.db")).unwrap();
    let mut out = vec![];
    let mut attempts = db
        .prepare("SELECT id, intent, outcome, damaged, head FROM attempts ORDER BY id")
        .unwrap();
    let mut rows = attempts.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let id: String = row.get(0).unwrap();
        let intent: Option<Vec<u8>> = row.get(1).unwrap();
        let outcome: Option<Vec<u8>> = row.get(2).unwrap();
        let head: String = row.get(4).unwrap();
        out.push((format!("{id}:intent"), intent.unwrap_or_default()));
        out.push((format!("{id}:outcome"), outcome.unwrap_or_default()));
        out.push((format!("{id}:head"), head.into_bytes()));
    }
    let mut closures = db
        .prepare("SELECT attempt_id, ordinal, record FROM closures ORDER BY attempt_id, ordinal")
        .unwrap();
    let mut rows = closures.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let id: String = row.get(0).unwrap();
        let ordinal: i64 = row.get(1).unwrap();
        let record: Vec<u8> = row.get(2).unwrap();
        out.push((format!("{id}:closure:{ordinal}"), record));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
#[test]
fn shared_outcomes_distinguish_native_failure_present_absent_conflict_and_unknown() {
    for (mode, status, process, package) in [
        ("present-fail", "process_failed", "failed", "exact_present"),
        ("absent", "package_absent", "success", "absent"),
        (
            "unavailable",
            "package_unavailable",
            "success",
            "unavailable",
        ),
        ("conflict", "package_conflict", "success", "conflict"),
    ] {
        let f = Fixture::new(mode);
        let out = f.install().arg("--yes").output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        let decoded: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let report = &decoded["installation"]["results"][0]["report"];
        assert_eq!(report["summary"]["status"], status);
        assert_eq!(report["outcome"]["process"], process);
        assert_eq!(report["outcome"]["package"], package);
        assert_eq!(report["summary"]["package"], package);
        assert!(report["summary"].get("binary").is_none());
        assert!(report["outcome"].get("binary").is_none());
        assert_eq!(report["summary"]["readiness_verified"], false);
        assert_eq!(report["summary"]["next_step"], "fresh_review");
        assert!(
            report["summary"]["next_step_hint"]
                .as_str()
                .unwrap()
                .contains("Check installed again")
        );
        let state_dir = f.host.state_dir.clone();
        let before = artifacts(&state_dir);
        let calls = f.calls();
        let attempts = f.attempts();
        assert_eq!(attempts[0]["summary"], report["summary"]);
        assert_eq!(attempts[0]["unresolved"], false);
        assert_eq!(before, artifacts(&state_dir));
        assert_eq!(calls, f.calls());
        assert_eq!(calls, "QQIQ");
        for (_, bytes) in &before {
            let text = std::str::from_utf8(bytes).unwrap();
            assert!(!text.contains("summary") && !text.contains("PRIVATE"));
        }
        assert!(!String::from_utf8(out.stdout).unwrap().contains("PRIVATE"));
        if mode == "present-fail" {
            assert!(
                report["summary"]["explanation"]
                    .as_str()
                    .unwrap()
                    .contains("even though a package was reported present")
            );
        }
    }
}
