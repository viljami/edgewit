use std::os::unix::fs::PermissionsExt as _;

use serde_json::json;

use super::*;

#[test]
fn channels_are_kept_where_others_cannot_read_them() {
    let dir = tempfile::tempdir().expect("a directory");
    assert_eq!(load(dir.path()).expect("none"), Channels::default());

    let channels: Channels = serde_json::from_value(json!({"hook": {"created_time_ms": 1, "last_updated_time_ms": 1,
        "config": {"name": "hook", "config_type": "webhook", "webhook": {"url": "http://a.example/"}}}}))
    .expect("channels");
    save(dir.path(), &channels).expect("saved");
    assert_eq!(load(dir.path()).expect("some"), channels);
    let mode = std::fs::metadata(dir.path().join("_notifications"))
        .expect("the directory")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);

    std::fs::write(dir.path().join(FILE), "[]").expect("written");
    let error = load(dir.path()).expect_err("it is damaged").to_string();
    assert!(
        error.contains("_notifications/channels.json is damaged"),
        "{error}"
    );
}
