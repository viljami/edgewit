//! Paths into a document, with OpenSearch's errors.

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::Document;

fn document(source: &Value) -> Document {
    let source: Map<String, Value> = source.as_object().cloned().unwrap_or_default();
    Document::new(
        source,
        &[
            ("_index", Some("logs".into())),
            ("_id", Some("1".into())),
            ("_routing", None),
        ],
        "2026-01-02T03:04:05Z".into(),
    )
}

#[rstest]
#[case("a.b", json!(1))]
#[case("_source.a.b", json!(1))]
#[case("l.1", json!("y"))]
#[case("_index", json!("logs"))]
#[case("_ingest.timestamp", json!("2026-01-02T03:04:05Z"))]
fn paths_name_fields_list_elements_and_metadata(#[case] path: &str, #[case] value: Value) {
    let doc = document(&json!({"a": {"b": 1}, "l": ["x", "y"]}));
    assert_eq!(doc.get(path).ok(), Some(&value));
}

#[rstest]
#[case("a.c", "field [c] not present as part of path [a.c]")]
#[case(
    "s.b",
    "cannot resolve [b] from object of type [java.lang.String] as part of path [s.b]"
)]
#[case("n.b", "cannot resolve [b] from null as part of path [n.b]")]
#[case(
    "l.x",
    "[x] is not an integer, cannot be used as an index as part of path [l.x]"
)]
#[case(
    "l.5",
    "[5] is out of bounds for array with length [2] as part of path [l.5]"
)]
fn a_path_that_does_not_resolve_says_why(#[case] path: &str, #[case] reason: &str) {
    let doc = document(&json!({"a": {}, "s": "x", "n": null, "l": [1, 2]}));
    assert_eq!(
        doc.get(path).map_err(|error| error.reason),
        Err(reason.to_owned())
    );
}

#[test]
fn set_creates_the_maps_on_the_way_and_replaces_list_elements() {
    let mut doc = document(&json!({"l": [1, 2]}));
    doc.set("a.b.c", json!(1)).unwrap();
    doc.set("l.1", json!(9)).unwrap();
    assert_eq!(doc.ctx()["a"], json!({"b": {"c": 1}}));
    assert_eq!(doc.ctx()["l"], json!([1, 9]));
}

#[rstest]
#[case(
    "s.b",
    "cannot set [b] with parent object of type [java.lang.String] as part of path [s.b]"
)]
#[case("n.x", "cannot set [x] with null parent as part of path [n.x]")]
fn set_refuses_a_parent_that_is_not_a_map(#[case] path: &str, #[case] reason: &str) {
    let mut doc = document(&json!({"s": "x", "n": null}));
    assert_eq!(
        doc.set(path, json!(1)).map_err(|error| error.reason),
        Err(reason.to_owned())
    );
}

#[test]
fn append_makes_a_list_and_skips_duplicates_unless_asked() {
    let mut doc = document(&json!({"one": "a", "list": ["a"]}));
    doc.append("one", json!(["b", "a"]), false).unwrap();
    doc.append("list", json!("a"), true).unwrap();
    doc.append("new", json!("x"), true).unwrap();
    assert_eq!(doc.ctx()["one"], json!(["a", "b"]));
    assert_eq!(doc.ctx()["list"], json!(["a", "a"]));
    assert_eq!(doc.ctx()["new"], json!(["x"]));
}

#[test]
fn remove_takes_the_value_and_reports_a_missing_one() {
    let mut doc = document(&json!({"a": {"b": 1}}));
    assert_eq!(doc.remove("a.b").ok(), Some(json!(1)));
    assert_eq!(
        doc.remove("a.b").map_err(|error| error.reason),
        Err("field [b] not present as part of path [a.b]".to_owned())
    );
}

#[test]
fn metadata_is_taken_out_as_text() {
    let mut doc = document(&json!({"a": 1}));
    doc.set("_routing", json!(7)).unwrap();
    assert_eq!(doc.take_metadata("_routing").as_deref(), Some("7"));
    assert_eq!(doc.take_metadata("_id").as_deref(), Some("1"));
    assert_eq!(
        doc.into_ctx(),
        json!({"_index": "logs", "a": 1})
            .as_object()
            .cloned()
            .unwrap()
    );
}

#[test]
fn null_is_present_but_cannot_be_processed() {
    let doc = document(&json!({"n": null}));
    assert!(doc.has("n"));
    assert_eq!(doc.get_present("n", true).ok(), Some(None));
    assert_eq!(
        doc.get_present("n", false).map_err(|error| error.reason),
        Err("field [n] is null, cannot process it.".to_owned())
    );
}
