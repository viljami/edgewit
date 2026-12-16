use serde_json::json;

use super::Store;
use crate::{catalog::IndexMeta, error::ErrorKind, ism::Policy};

fn policy(id: &str, template: Option<&str>, now: i64) -> Policy {
    let mut body = json!({"policy": {"description": "d", "default_state": "hot", "states": [{"name": "hot"}]}});
    if let Some(pattern) = template {
        body["policy"]["ism_template"] = json!({"index_patterns": [pattern], "priority": 1});
    }
    Policy::parse(id, body.to_string().as_bytes(), now).unwrap()
}

fn index(name: &str, created: u64) -> IndexMeta {
    IndexMeta {
        creation_date: created,
        ..IndexMeta::new(name).unwrap()
    }
}

#[test]
fn policies_are_versioned_like_documents_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let (created, is_new) = store.put(policy("p", None, 1), None).unwrap();
    assert!(is_new);
    assert_eq!((created.seq_no, created.version), (0, 1));
    let conflict = store.put(policy("p", None, 2), None).unwrap_err();
    assert_eq!(conflict.kind, ErrorKind::VersionConflictEngineException);
    let stale = store.put(policy("p", None, 2), Some(9)).unwrap_err();
    assert!(
        stale.reason.contains("required seqNo [9]"),
        "{}",
        stale.reason
    );
    let (replaced, is_new) = store.put(policy("p", None, 2), Some(0)).unwrap();
    assert!(!is_new);
    assert_eq!((replaced.seq_no, replaced.version), (1, 2));

    let reopened = Store::new(dir.path());
    assert_eq!(reopened.get("p").unwrap(), replaced);
    assert_eq!(reopened.delete("p").unwrap(), (3, 2));
    assert_eq!(reopened.get("p").unwrap_err().reason, "Policy not found");
}

#[test]
fn indices_are_added_removed_and_matched_by_ism_templates() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.put(policy("p", Some("logs-*"), 10), None).unwrap();
    let logs = index("logs-1", 20);
    let older = index("logs-0", 5);
    let other = index("other", 20);

    store.on_created(&logs).unwrap();
    store.on_created(&older).unwrap();
    store.on_created(&other).unwrap();
    assert_eq!(store.managed(&logs).unwrap().unwrap().policy_id, "p");
    assert!(
        store.managed(&older).unwrap().is_none(),
        "created before the template"
    );
    assert!(store.managed(&other).unwrap().is_none());

    let added = store.add(&[logs.clone(), other.clone()], "p").unwrap();
    assert_eq!(added.updated, 1);
    assert_eq!(added.failed.len(), 1);
    assert_eq!(
        store
            .add(std::slice::from_ref(&other), "missing")
            .unwrap_err()
            .reason,
        "Could not find policy=missing"
    );
    let removed = store.remove(&[logs.clone(), older]).unwrap();
    assert_eq!((removed.updated, removed.failed.len()), (1, 1));

    let recreated = index("other", 30);
    assert!(
        store.managed(&recreated).unwrap().is_none(),
        "a new index under an old name is not managed"
    );
}
