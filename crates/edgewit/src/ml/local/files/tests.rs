//! Which files stay.

use serde_json::json;
use tempfile::TempDir;

use super::*;

#[test]
fn only_the_files_of_known_models_stay() {
    let data = TempDir::new().unwrap();
    let known = "a".repeat(64);
    let registry: Registry = serde_json::from_value(json!({"models": {"next": 1, "entries": {
        "m": {"version": 1, "seq_no": 0, "body": {
            "name": "m", "model_group_id": "g", "model_version": 1, "model_state": "REGISTERED", "created_time": 0,
            "last_updated_time": 0, "content": {"model_format": "ONNX", "model_content_hash_value": known}
        }}
    }}}))
    .unwrap();
    remove_unknown(data.path(), &registry).unwrap();
    let root = data.path().join(DIR);
    for name in [known.as_str(), "b", UNPACKED] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("model.onnx"), "x").unwrap();
    }
    fs::write(root.join(ARCHIVE), "x").unwrap();
    remove_unknown(data.path(), &registry).unwrap();
    let left: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, [known]);
}

#[test]
fn a_directory_is_named_by_a_hash() {
    assert!(is_hash(&"0aF".repeat(22)[..64]));
    for name in ["", "../x", &"a".repeat(63), &"g".repeat(64)] {
        assert!(!is_hash(name), "{name}");
    }
}
