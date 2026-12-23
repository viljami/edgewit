//! The mapping parameters `null_value`, `copy_to`, `coerce` and `meta`, and those that change nothing, as OpenSearch 3.10.1
//! answers them (ADR 0203).
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{call::call, index::unique_name, transcript::Transcript};

/// Every type that has parameters, each with a `null_value` for those that take one.
const TYPES: [(&str, &str); 17] = [
    ("long", "7"),
    ("integer", "7"),
    ("double", "1.5"),
    ("half_float", "1.5"),
    ("scaled_float", "1.5"),
    ("unsigned_long", "7"),
    ("date", "\"2020-01-01\""),
    ("date_nanos", "\"2020-01-01\""),
    ("boolean", "\"true\""),
    ("ip", "\"10.0.0.1\""),
    ("keyword", "\"x\""),
    ("wildcard", "\"x\""),
    ("text", "\"x\""),
    ("binary", "\"eA==\""),
    ("geo_point", "\"1,2\""),
    ("geo_shape", "\"POINT(1 2)\""),
    ("completion", "\"x\""),
];

fn field(kind: &str, parameters: &Value) -> Value {
    let mut field = json!({ "type": kind });
    if kind == "scaled_float" {
        field["scaling_factor"] = 100.into();
    }
    for (name, value) in parameters.as_object().unwrap() {
        field[name] = value.clone();
    }
    field
}

/// The field as `GET` shows it, or why it is refused.
async fn mapped(field: &Value) -> Value {
    let index = unique_name("field-parameters");
    let body = json!({"mappings": {"properties": {"f": field}}}).to_string();
    let (status, answer) = call("PUT", &format!("/{index}"), Some(&body)).await;
    if status != StatusCode::OK {
        return answer["error"]["reason"].clone();
    }
    let (_, shown) = call("GET", &format!("/{index}/_mapping"), None).await;
    call("DELETE", &format!("/{index}"), None).await;
    shown[&index]["mappings"]["properties"]["f"].clone()
}

#[rstest]
#[case::null_value("null_value")]
#[case::coerce("coerce")]
#[case::copy_to("copy_to")]
#[case::meta("meta")]
#[case::skip_list("skip_list")]
#[case::eager("eager_global_ordinals")]
#[case::boost("boost")]
#[tokio::test]
async fn which_types_have(#[case] parameter: &str) {
    let mut shown = Map::new();
    for (kind, null) in TYPES {
        let value = match parameter {
            "null_value" => serde_json::from_str(null).unwrap(),
            "copy_to" => json!("z"),
            "meta" => json!({"unit": "ms"}),
            "boost" => json!(1.0),
            _ => json!(true),
        };
        let field = field(kind, &json!({ parameter: value }));
        shown.insert(kind.to_owned(), mapped(&field).await);
    }
    assert_json_snapshot!(parameter, shown);
}

/// A type and what its mapping says.
fn values() -> Vec<(&'static str, Value)> {
    vec![
        ("long", json!({"null_value": "7"})),
        ("long", json!({"null_value": null})),
        ("long", json!({"null_value": "x"})),
        ("long", json!({"null_value": 1.5})),
        ("long", json!({"null_value": [1]})),
        ("integer", json!({"null_value": 2_147_483_648_u32})),
        ("byte", json!({"null_value": 200})),
        ("byte", json!({"null_value": "1.0"})),
        ("unsigned_long", json!({"null_value": -1})),
        ("double", json!({"null_value": "NaN"})),
        ("half_float", json!({"null_value": 70000})),
        ("scaled_float", json!({"null_value": "x"})),
        ("boolean", json!({"null_value": "TRUE"})),
        ("date", json!({"null_value": "x"})),
        ("ip", json!({"null_value": 7})),
        ("keyword", json!({"null_value": 1.5})),
        ("geo_point", json!({"null_value": [1, 2]})),
        ("geo_point", json!({"null_value": {"lat": 100, "lon": 1}})),
        ("long", json!({"coerce": "false"})),
        ("long", json!({"coerce": "x"})),
        ("long", json!({"coerce": null})),
        ("text", json!({"copy_to": ["y", "z"]})),
        ("text", json!({"copy_to": []})),
        ("text", json!({"copy_to": 7})),
        ("long", json!({"meta": {}})),
        ("long", json!({"meta": {"a": 1}})),
        ("keyword", json!({"meta": "x"})),
        ("long", json!({"skip_list": "x"})),
        (
            "long",
            json!({"boost": 2, "similarity": "zz", "index_options": "x"}),
        ),
        ("text", json!({"similarity": "BM25"})),
        ("keyword", json!({"similarity": "zz"})),
        ("text", json!({"boost": "x"})),
        ("text", json!({"index_options": "positions"})),
        ("text", json!({"index_options": "offsets"})),
        ("text", json!({"index_options": "x"})),
        ("keyword", json!({"index_options": "docs"})),
        ("keyword", json!({"index_options": "positions"})),
    ]
}

#[tokio::test]
async fn values_of_a_parameter() {
    let mut shown = Vec::new();
    for (kind, parameters) in values() {
        let answer = mapped(&field(kind, &parameters)).await;
        shown.push(json!({"type": kind, "parameters": parameters, "answer": answer}));
    }
    assert_json_snapshot!(shown);
}

/// A type, what its mapping says, and what an update says.
fn changes() -> Vec<(&'static str, Value, Value)> {
    vec![
        ("long", json!({"null_value": 7}), json!({"null_value": 8})),
        ("scaled_float", json!({}), json!({"null_value": 1})),
        ("boolean", json!({"null_value": true}), json!({})),
        (
            "geo_point",
            json!({"null_value": "1,2"}),
            json!({"null_value": "1,3"}),
        ),
        ("long", json!({"skip_list": true}), json!({})),
        ("long", json!({"coerce": false}), json!({})),
        ("text", json!({"copy_to": "z"}), json!({"copy_to": "y"})),
        ("text", json!({"copy_to": "z"}), json!({})),
        (
            "geo_shape",
            json!({"copy_to": "z", "meta": {"a": "b"}}),
            json!({}),
        ),
        (
            "date",
            json!({"meta": {"a": "b"}}),
            json!({"meta": {"c": "d"}}),
        ),
        ("keyword", json!({}), json!({"copy_to": "t.raw"})),
    ]
}

#[tokio::test]
async fn updates() {
    let mut shown = Vec::new();
    for (kind, before, after) in changes() {
        let mut t = Transcript::create(
            "field-parameters-update",
            &json!({"mappings": {"properties": {
                "f": field(kind, &before),
                "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
            }}}),
        )
        .await;
        let update = json!({"properties": {"f": field(kind, &after)}});
        t.send("PUT", "/{index}/_mapping", Some(&update.to_string()))
            .await;
        t.send("GET", "/{index}/_mapping", None).await;
        shown.push(json!({"type": kind, "before": before, "steps": t.finish().await}));
    }
    assert_json_snapshot!(shown);
}

/// Where a field cannot be copied to.
#[rstest]
#[case::object("a", "o")]
#[case::multi_field("a", "t.raw")]
#[case::under_a_field("a", "a.b")]
#[case::from_a_multi_field("t.fields.raw", "a")]
#[case::into_nested("a", "n.b")]
#[case::to_another_nested("n.properties.b", "m.b")]
#[tokio::test]
async fn copies_that_are_refused(#[case] from: &str, #[case] to: &str) {
    let mut properties = json!({
        "a": {"type": "keyword"},
        "o": {"properties": {"b": {"type": "keyword"}}},
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "n": {"type": "nested", "properties": {"b": {"type": "keyword"}}},
        "m": {"type": "nested", "properties": {"b": {"type": "keyword"}}},
    });
    let pointer = format!("/{}/copy_to", from.replace('.', "/"));
    let (parent, _) = pointer.rsplit_once('/').unwrap();
    properties.pointer_mut(parent).unwrap()["copy_to"] = to.into();
    let body = json!({ "mappings": {"properties": properties} });
    let index = unique_name("copies-refused");
    let (status, created) = call("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let template = json!({ "index_patterns": [index], "template": body });
    let path = format!("/_index_template/{index}");
    let (_, stored) = call("PUT", &path, Some(&template.to_string())).await;
    call("DELETE", &path, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let shown = json!({
        "create": created["error"],
        "template": stored["error"]["type"],
    });
    insta::with_settings!({snapshot_suffix => format!("{from}-{to}").replace('.', "_")}, {
        assert_json_snapshot!("copies_that_are_refused", shown);
    });
}
