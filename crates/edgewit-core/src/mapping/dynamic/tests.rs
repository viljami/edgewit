use serde_json::{Map, Value, json};

use crate::mapping::Mappings;

fn object(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("not an object: {value}")
    };
    map
}

/// The fields `document` adds to `mappings`, as a `PUT /{index}/_mapping` body.
fn added(mappings: &Value, document: Value) -> Option<Value> {
    Mappings::parse(mappings)
        .unwrap()
        .dynamic_fields(&object(document))
        .map(|update| update.render())
}

#[test]
fn values_get_opensearchs_default_types() {
    let document = json!({
        "name": "Ada", "count": 3, "ratio": 0.5, "ok": true, "at": "2026-12-17T21:14:00Z", "day": "2026-12-17",
        "year": "2026", "nothing": null, "tags": ["a", "b"], "empty": [], "owner": {"id": 7},
    });
    let keyword =
        json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}});

    assert_eq!(
        added(&json!({"dynamic": true}), document),
        Some(json!({"properties": {
            "at": {"type": "date"}, "count": {"type": "long"}, "day": {"type": "date"}, "name": keyword,
            "ok": {"type": "boolean"}, "owner": {"properties": {"id": {"type": "long"}}}, "ratio": {"type": "float"},
            "tags": keyword, "year": keyword,
        }}))
    );
}

#[test]
fn only_new_fields_are_added_at_any_depth() {
    let mappings = json!({"dynamic": true, "properties": {
        "count": {"type": "keyword"}, "owner": {"properties": {"id": {"type": "long"}}},
    }});

    assert_eq!(
        added(
            &mappings,
            json!({"count": 3, "owner": {"id": 1, "name": "x"}, "owner.age": 4})
        ),
        Some(
            json!({"properties": {"owner": {"properties": {"age": {"type": "long"}, "name": {
                "type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}},
            }}}}})
        )
    );
    assert_eq!(
        added(&mappings, json!({"count": 3, "owner": {"id": 2}})),
        None
    );
}

#[test]
fn the_first_value_of_an_array_decides() {
    assert_eq!(
        added(
            &json!({"dynamic": true}),
            json!({"n": [null, 1, "x"], "o": [{"a": 1}, {"b": true}]})
        ),
        Some(json!({"properties": {
            "n": {"type": "long"}, "o": {"properties": {"a": {"type": "long"}, "b": {"type": "boolean"}}},
        }}))
    );
}

#[test]
fn the_default_adds_new_fields_as_opensearch_does() {
    assert_eq!(
        added(&json!({}), json!({"x": 1})),
        Some(json!({"properties": {"x": {"type": "long"}}}))
    );
}

#[test]
fn strict_and_false_add_nothing() {
    assert_eq!(added(&json!({"dynamic": "strict"}), json!({"x": 1})), None);
    assert_eq!(added(&json!({"dynamic": false}), json!({"x": 1})), None);
}
