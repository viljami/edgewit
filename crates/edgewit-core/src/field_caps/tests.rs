use serde_json::json;

use super::render;
use crate::{catalog::IndexMeta, mapping::Mappings};

fn index(name: &str, mappings: &serde_json::Value) -> IndexMeta {
    let mut meta = IndexMeta::new(name).unwrap();
    meta.mappings = Mappings::parse(mappings).unwrap();
    meta
}

#[test]
fn lists_leaves_multi_fields_and_their_objects() {
    let logs = index(
        "logs",
        &json!({"properties": {
            "message": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
            "host": {"properties": {"name": {"type": "keyword"}}},
        }}),
    );
    let body = render(&[logs], &["message*", "host.*"], false);
    assert_eq!(
        body,
        json!({
            "indices": ["logs"],
            "fields": {
                "host": {"object": {"type": "object", "searchable": false, "aggregatable": false}},
                "host.name": {"keyword": {"type": "keyword", "searchable": true, "aggregatable": true}},
                "message": {"text": {"type": "text", "searchable": true, "aggregatable": false}},
                "message.raw": {"keyword": {"type": "keyword", "searchable": true, "aggregatable": true}},
            }
        })
    );
}

#[test]
fn conflicting_types_and_unmapped_indices_name_their_indices() {
    let a = index("a", &json!({"properties": {"n": {"type": "long"}}}));
    let b = index("b", &json!({"properties": {"n": {"type": "keyword"}}}));
    let c = index("c", &json!({}));
    let body = render(&[c, b, a], &["n"], true);
    assert_eq!(body["indices"], json!(["a", "b", "c"]));
    assert_eq!(
        body["fields"]["n"],
        json!({
            "keyword": {"type": "keyword", "searchable": true, "aggregatable": true, "indices": ["b"]},
            "long": {"type": "long", "searchable": true, "aggregatable": true, "indices": ["a"]},
            "unmapped": {"type": "unmapped", "searchable": false, "aggregatable": false, "indices": ["c"]},
        })
    );
}

#[test]
fn a_star_includes_the_metadata_fields() {
    let body = render(&[index("logs", &json!({}))], &["*"], false);
    assert_eq!(
        body["fields"]["_id"],
        json!({"_id": {"type": "_id", "searchable": true, "aggregatable": true}})
    );
    assert_eq!(body["fields"]["_doc_count"]["long"]["type"], "long");
    assert_eq!(body["fields"].as_object().unwrap().len(), 11);
}
