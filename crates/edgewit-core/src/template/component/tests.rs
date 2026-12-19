//! Component templates: parsing and composing.

use serde_json::json;

use super::{parse, render};
use crate::{error::ErrorKind, template::Templates};

#[test]
fn a_component_template_renders_as_it_was_given() {
    let template = parse(
        "c",
        br#"{"template":{"settings":{"number_of_shards":2},"aliases":{"a":{}}},"version":3,"_meta":{"x":1}}"#,
    )
    .unwrap();

    assert_eq!(
        render(&template),
        json!({
            "template": {"settings": {"index": {"number_of_shards": "2"}}, "aliases": {"a": {}}},
            "version": 3,
            "_meta": {"x": 1},
        })
    );
}

#[test]
fn a_component_template_needs_a_template_and_known_keys() {
    let missing = parse("c", b"{}").unwrap_err();
    let unknown = parse("c", br#"{"foo":1}"#).unwrap_err();

    assert_eq!(missing.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(missing.reason, "Required [template]");
    assert_eq!(unknown.kind, ErrorKind::XContentParseException);
    assert_eq!(
        unknown.reason,
        "[1:2] [component_template] unknown field [foo]"
    );
}

#[test]
fn components_go_under_the_index_template_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let components = Templates::components(dir.path());
    let first = br#"{"template":{"settings":{"number_of_shards":2,"number_of_replicas":1},"mappings":{"properties":{"a":{"type":"keyword"}}},"aliases":{"x":{}}}}"#;
    let second =
        br#"{"template":{"mappings":{"properties":{"a":{"type":"text"},"b":{"type":"long"}}}}}"#;
    components
        .put("c1", parse("c1", first).unwrap(), false)
        .unwrap();
    components
        .put("c2", parse("c2", second).unwrap(), false)
        .unwrap();
    let template = crate::template::parse(
        "t",
        br#"{"index_patterns":["l-*"],"composed_of":["c1","c2","gone"],"template":{"settings":{"number_of_replicas":0}}}"#,
    )
    .unwrap();

    let composed = components.compose(template).unwrap();

    assert_eq!(
        composed.render()["template"],
        json!({
            "settings": {"index": {"number_of_shards": "2", "number_of_replicas": "0"}},
            "mappings": {"properties": {"a": {"type": "text"}, "b": {"type": "long"}}},
            "aliases": {"x": {}},
        })
    );
    assert_eq!(
        components
            .missing(&["c1".to_owned(), "gone".to_owned()])
            .unwrap(),
        ["gone"]
    );
}
