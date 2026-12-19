//! The stored pipelines.

use serde_json::json;

use super::Pipelines;

#[test]
fn pipelines_are_kept_on_disk_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Pipelines::new(dir.path());
    store
        .put(
            "logs",
            json!({"description": "d", "processors": [{"set": {"field": "a", "value": 1}}]}),
        )
        .unwrap();
    store.put("other", json!({"processors": []})).unwrap();

    let again = Pipelines::new(dir.path());
    let found = again.get(Some("lo*")).unwrap();
    assert_eq!(
        found,
        [(
            "logs".to_owned(),
            json!({"description": "d", "processors": [{"set": {"field": "a", "value": 1}}]})
        )]
    );
    assert!(again.pipeline("other").unwrap().is_some());
    assert!(again.get(Some("nope")).unwrap().is_empty());
}

#[test]
fn a_refused_body_is_not_stored_and_delete_needs_a_match() {
    let store = Pipelines::default();
    assert!(
        store
            .put("bad", json!({"processors": [{"nope": {}}]}))
            .is_err()
    );
    assert!(store.get(None).unwrap().is_empty());
    store.put("a1", json!({"processors": []})).unwrap();
    store.put("a2", json!({"processors": []})).unwrap();
    assert_eq!(
        store.delete("nope").unwrap_err().reason,
        "pipeline [nope] is missing"
    );
    store.delete("a*").unwrap();
    assert!(store.get(None).unwrap().is_empty());
}
