use serde_json::{Map, Value, json};

use super::*;

#[test]
fn a_base_path_prefixes_the_keys() {
    let base = BasePath::new("/snaps/");
    assert_eq!(base.as_str(), "snaps");
    assert_eq!(base.name("s1/snapshot.json"), "snaps/s1/snapshot.json");
    assert_eq!(base.name(""), "snaps");
    assert_eq!(base.key("snaps/s1/snapshot.json"), Some("s1/snapshot.json"));
    assert_eq!(base.key("other/s1"), None);
    assert_eq!(base.key("snapshots/s1"), None);
    assert_eq!(base.under(""), "snaps/");
    assert_eq!(base.under("s1"), "snaps/s1/");

    let root = BasePath::new("");
    assert_eq!(root.name("s1"), "s1");
    assert_eq!(root.key("s1"), Some("s1"));
    assert_eq!(root.under(""), "");
    assert_eq!(root.under("s1"), "s1/");
}

#[test]
fn listed_objects_become_sorted_store_objects() {
    let base = BasePath::new("b");
    let objects = base.objects(
        vec![
            ("b/z".to_owned(), 2, "1970-01-01T00:00:01Z".to_owned()),
            ("elsewhere".to_owned(), 1, String::new()),
            ("b/a".to_owned(), 1, "garbage".to_owned()),
        ],
        |at| at.parse().ok(),
    );
    let keys: Vec<_> = objects.iter().map(|object| object.key.as_str()).collect();
    assert_eq!(keys, ["a", "z"]);
    assert_eq!(objects[0].modified, SystemTime::UNIX_EPOCH);
    assert_eq!(
        objects[1].modified,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1)
    );
}

#[test]
fn children_are_the_names_under_a_prefix() {
    let prefixes = ["b/s2/".to_owned(), "b/s1/".to_owned(), "c/x/".to_owned()];
    assert_eq!(children("b/", &prefixes), ["s1", "s2"]);
}

#[test]
fn a_secret_setting_is_refused() {
    let repository = |settings: Value| Repository {
        kind: "x".to_owned(),
        settings: settings.as_object().cloned().unwrap_or_else(Map::new),
    };
    assert!(refuse_secrets("r", &repository(json!({"bucket": "b"})), &["key"], "K").is_ok());
    let refused =
        refuse_secrets("r", &repository(json!({"key": "changeme"})), &["key"], "K").unwrap_err();
    assert_eq!(
        refused.reason,
        "[r] setting [key] is insecure: credentials are not repository settings, set K on every node"
    );
    assert_eq!(
        setting(&repository(json!({"bucket": "b", "n": 1})), "bucket"),
        "b"
    );
    assert_eq!(setting(&repository(json!({"n": 1})), "n"), "");
}
