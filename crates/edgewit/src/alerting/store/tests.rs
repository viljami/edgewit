use std::fs;

use serde_json::json;

use super::*;

#[test]
fn monitors_are_there_after_a_restart() {
    let data = tempfile::tempdir().expect("a directory");
    assert_eq!(load(data.path()).expect("no file"), Monitors::default());
    let user = User {
        name: "ann".to_owned(),
        backend_roles: vec!["ops".to_owned()],
        attributes: BTreeMap::new(),
        security_roles: Vec::new(),
    };
    let stored = Stored {
        version: 2,
        seq_no: 4,
        monitor: json!({"name": "errors"}),
        user: Some(user),
        owners: None,
    };
    let rule = StoredRule {
        version: 1,
        seq_no: 3,
        log_type: "linux".to_owned(),
        text: "title: errors".to_owned(),
    };
    let monitors = Monitors {
        next: 5,
        monitors: BTreeMap::from([("m1".to_owned(), stored.clone())]),
        workflows: BTreeMap::from([("w1".to_owned(), stored.clone())]),
        detectors: BTreeMap::from([("d1".to_owned(), stored.clone())]),
        rules: BTreeMap::from([("r1".to_owned(), rule)]),
        correlations: BTreeMap::from([("c1".to_owned(), stored)]),
    };
    save(data.path(), &monitors).expect("a place");
    assert_eq!(load(data.path()).expect("monitors"), monitors);
}

#[test]
fn a_damaged_file_is_not_taken_for_an_empty_one() {
    let data = tempfile::tempdir().expect("a directory");
    fs::create_dir(data.path().join("_alerting")).expect("a directory");
    fs::write(data.path().join(FILE), "{").expect("a file");
    let err = load(data.path()).expect_err("a damaged file").to_string();
    assert!(
        err.starts_with("_alerting/monitors.json is damaged"),
        "{err}"
    );
}

/// An older Edgewit can still read the file while there is no workflow, detector or rule.
#[test]
fn a_file_without_workflows_is_as_it_was() {
    let written = serde_json::to_value(Monitors::default()).expect("JSON");
    assert_eq!(written, json!({"next": 0, "monitors": {}}));
    let read: Monitors = serde_json::from_value(written).expect("monitors");
    assert_eq!(read, Monitors::default());
}
