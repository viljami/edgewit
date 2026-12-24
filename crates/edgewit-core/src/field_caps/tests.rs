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
fn a_path_in_a_flat_object_is_listed_by_its_name() {
    let pods = index(
        "pods",
        &json!({"properties": {
            "f": {"type": "flat_object"},
            "n": {"type": "flat_object", "index": false},
            "w": {"type": "wildcard"},
            "b": {"type": "binary", "doc_values": true},
            "s": {"type": "binary", "store": true},
            "bare": {"type": "long", "doc_values": false},
        }}),
    );
    let caps = |kind: &str, searchable: bool, aggregatable: bool| {
        let shown = json!({"type": kind, "searchable": searchable, "aggregatable": aggregatable});
        json!({ kind: shown })
    };
    let body = render(
        &[pods],
        &["*b*", "f", "f.a", "f.*", "n.a", "s", "w", "w.x"],
        false,
    );
    assert_eq!(
        body["fields"],
        json!({
            "b": caps("binary", false, true),
            "bare": caps("long", true, false),
            "f": caps("flat_object", true, false),
            "f.a": caps("flat_object", true, false),
            "n.a": caps("flat_object", false, false),
            "s": caps("binary", false, false),
            "w": caps("wildcard", true, true),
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
    let mapped = json!({"properties": {"k": {"type": "keyword"}}});
    let body = render(&[index("logs", &mapped)], &["*"], false);
    assert_eq!(
        body["fields"]["_id"],
        json!({"_id": {"type": "_id", "searchable": true, "aggregatable": true}})
    );
    assert_eq!(body["fields"]["_doc_count"]["long"]["type"], "long");
    assert_eq!(body["fields"].as_object().unwrap().len(), 13);
}

#[test]
fn an_index_without_a_mapping_has_no_metadata_fields() {
    let body = render(&[index("logs", &json!({}))], &["*"], false);

    assert_eq!(body["fields"], json!({}));
}

#[test]
fn the_meta_of_every_index() {
    let field = |meta| json!({"properties": {"f": {"type": "long", "meta": meta}}});
    let indices = [
        index("a", &field(json!({"unit": "ms", "kind": "gauge"}))),
        index("b", &field(json!({"unit": "s"}))),
    ];
    let body = render(&indices, &["f"], false);
    assert_eq!(
        body["fields"]["f"]["long"]["meta"],
        json!({"kind": ["gauge"], "unit": ["ms", "s"]})
    );
}
