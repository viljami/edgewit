use serde_json::Value;

use super::*;

#[test]
fn documents_never_change_and_fit_the_mapping() {
    assert_eq!(document(7), document(7));
    assert_ne!(document(7), document(8));
    let doc: Value = serde_json::from_str(&document(123_456)).unwrap();
    let mapping: Value = serde_json::from_str(&index()).unwrap();
    let fields = mapping["mappings"]["properties"].as_object().unwrap();
    for key in doc.as_object().unwrap().keys() {
        assert!(fields.contains_key(key), "{key} is not mapped");
    }
}

#[test]
fn bulk_bodies_are_ndjson_with_a_final_newline() {
    let body = bulk(10..12);
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], r#"{"index":{"_id":"10"}}"#);
    assert_eq!(lines[3], document(11));
    assert!(body.ends_with('\n'));
}
