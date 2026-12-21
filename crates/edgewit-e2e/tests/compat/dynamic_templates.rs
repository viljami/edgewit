//! Dynamic templates and the `strict_allow_templates` and `false_allow_templates` values of `dynamic`, as
//! OpenSearch 3.10.1 maps new fields with them.
//! <https://docs.opensearch.org/3.10/mappings/dynamic-templates/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    rejection::refused_create_root_cause,
};

/// What indexing `document` into a fresh index created with `mappings` answers, and the mappings after it.
async fn indexed(mappings: &Value, document: &Value) -> (StatusCode, Value, Value) {
    let name = unique_name("templates");
    let body = json!({"settings": {"number_of_replicas": 0}, "mappings": mappings});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_doc/1?refresh=true"),
        Some(&document.to_string()),
    )
    .await;
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    delete_index_quietly(&name).await;
    (
        status,
        answer,
        mapping[&name]["mappings"]["properties"].clone(),
    )
}

/// The fields `document` maps in a fresh index created with `mappings`.
async fn mapped(mappings: Value, document: &Value) -> Value {
    let (status, answer, properties) = indexed(&mappings, document).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    properties
}

fn text() -> Value {
    json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}})
}

#[tokio::test]
async fn templates_are_kept_and_shown() {
    let name = unique_name("templates-shown");
    let templates = json!([
        {"ids": {"match": "*_id", "mapping": {"type": "keyword"}}},
        {"any": {"match_mapping_type": "*", "mapping": {"type": "keyword"}}},
        {"re": {"match_pattern": "regex", "match": "^num_\\d+$", "mapping": {"type": "double"}}},
    ]);
    let body = json!({"mappings": {"dynamic_templates": templates}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        mapping[&name]["mappings"],
        json!({"dynamic_templates": templates})
    );
}

#[tokio::test]
async fn the_first_matching_template_wins() {
    let properties = mapped(
        json!({"dynamic_templates": [
            {"ids": {"match": "*_id", "mapping": {"type": "keyword"}}},
            {"longs": {"match_mapping_type": "long", "mapping": {"type": "integer"}}},
        ]}),
        &json!({"user_id": 5, "count": 3, "o": {"x_id": 2}, "name": "x"}),
    )
    .await;

    assert_eq!(
        properties,
        json!({
            "count": {"type": "integer"},
            "name": text(),
            "o": {"properties": {"x_id": {"type": "keyword"}}},
            "user_id": {"type": "keyword"},
        })
    );
}

#[rstest]
#[case::by_detected_type(
    json!({"match_mapping_type": "string", "mapping": {"type": "keyword"}}),
    json!({"a": "x", "b": 1, "c": {"d": "y"}}),
    json!({"a": {"type": "keyword"}, "b": {"type": "long"}, "c": {"properties": {"d": {"type": "keyword"}}}})
)]
#[case::by_path(
    json!({"path_match": "o.*", "path_unmatch": "o.skip", "mapping": {"type": "keyword"}}),
    json!({"o": {"a": 1, "skip": 2}, "a": 3}),
    json!({"a": {"type": "long"}, "o": {"properties": {"a": {"type": "keyword"}, "skip": {"type": "long"}}}})
)]
#[case::by_path_at_any_depth(
    json!({"path_match": "*.ip", "mapping": {"type": "keyword"}}),
    json!({"a": {"b": {"ip": "x"}}, "ip": "y"}),
    json!({"a": {"properties": {"b": {"properties": {"ip": {"type": "keyword"}}}}}, "ip": text()})
)]
#[case::by_regex(
    json!({"match_pattern": "regex", "match": "^num_\\d+$", "mapping": {"type": "double"}}),
    json!({"num_1": 1, "num_x": 2}),
    json!({"num_1": {"type": "double"}, "num_x": {"type": "long"}})
)]
#[case::placeholders(
    json!({"match": "*", "mapping": {"type": "{dynamic_type}"}}),
    json!({"a": "x", "b": 1.5, "c": true}),
    json!({"a": {"type": "text"}, "b": {"type": "float"}, "c": {"type": "boolean"}})
)]
#[case::date_keeps_detected_format(
    json!({"match_mapping_type": "date", "mapping": {"type": "date"}}),
    json!({"a": "2025/05/26", "b": "2025-05-26"}),
    json!({
        "a": {"type": "date", "format": "yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis", "print_format": "yyyy/MM/dd HH:mm:ss"},
        "b": {"type": "date"},
    })
)]
#[case::date_as_keyword(
    json!({"match_mapping_type": "date", "mapping": {"type": "keyword"}}),
    json!({"a": "2025/05/26"}),
    json!({"a": {"type": "keyword"}})
)]
#[case::disabled_object(
    json!({"match_mapping_type": "object", "mapping": {"type": "object", "enabled": false}}),
    json!({"o": {"a": 1}}),
    json!({"o": {"type": "object", "enabled": false}})
)]
#[case::array_by_its_values(
    json!({"match": "a", "match_mapping_type": "string", "mapping": {"type": "keyword"}}),
    json!({"a": ["x", "y"], "a2": "z"}),
    json!({"a": {"type": "keyword"}, "a2": text()})
)]
#[tokio::test]
async fn templates_select_fields(
    #[case] template: Value,
    #[case] document: Value,
    #[case] properties: Value,
) {
    let mappings = json!({"dynamic_templates": [{"t": template}]});

    assert_eq!(mapped(mappings, &document).await, properties);
}

#[tokio::test]
async fn numeric_detection_feeds_the_template_types() {
    let properties = mapped(
        json!({"numeric_detection": true, "dynamic_templates": [
            {"t": {"match_mapping_type": "long", "mapping": {"type": "keyword"}}},
        ]}),
        &json!({"a": "12", "b": "1.5"}),
    )
    .await;

    assert_eq!(
        properties,
        json!({"a": {"type": "keyword"}, "b": {"type": "float"}})
    );
}

#[tokio::test]
async fn an_object_template_can_make_the_object_strict() {
    let (status, answer, _) = indexed(
        &json!({"dynamic_templates": [{"o": {"match": "o", "mapping": {"dynamic": "strict"}}}]}),
        &json!({"o": {"a": 1}}),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["reason"],
        "mapping set to strict, dynamic introduction of [a] within [o] is not allowed"
    );
}

/// Templates of `strict_allow_templates` and `false_allow_templates` indexes.
fn allow_templates(dynamic: &str) -> Value {
    json!({"dynamic": dynamic, "dynamic_templates": [
        {"o": {"match": "o", "mapping": {"type": "object"}}},
        {"k": {"match": "k*", "mapping": {"type": "keyword"}}},
    ]})
}

#[tokio::test]
async fn strict_allow_templates_maps_only_templated_fields() {
    let templated = mapped(
        allow_templates("strict_allow_templates"),
        &json!({"ka": "x", "o": {"kb": "y"}}),
    )
    .await;
    let (status, answer, _) = indexed(
        &allow_templates("strict_allow_templates"),
        &json!({"ka": "x", "b": "y"}),
    )
    .await;

    assert_eq!(
        templated,
        json!({"ka": {"type": "keyword"}, "o": {"properties": {"kb": {"type": "keyword"}}}})
    );
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["type"], "strict_dynamic_mapping_exception");
    assert_eq!(
        answer["error"]["reason"],
        "mapping set to strict_allow_templates, dynamic introduction of [b] within [_doc] is not allowed"
    );
}

#[tokio::test]
async fn false_allow_templates_ignores_other_fields() {
    let properties = mapped(
        allow_templates("false_allow_templates"),
        &json!({"ka": "x", "b": "y"}),
    )
    .await;

    assert_eq!(properties, json!({"ka": {"type": "keyword"}}));
}

#[tokio::test]
async fn a_template_type_that_does_not_exist_refuses_the_document() {
    let (status, answer, _) = indexed(
        &json!({"dynamic_templates": [{"bad": {"match": "x", "mapping": {"type": "nope"}}}]}),
        &json!({"o": {"x": 1}}),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["type"], "mapper_parsing_exception");
    assert_eq!(
        answer["error"]["reason"],
        "failed to find type parsed [nope] for [x]"
    );
}

#[rstest]
#[case::no_mapping(
    r#"{"mappings":{"dynamic_templates":[{"t":{"match":"a"}}]}}"#,
    "template must have mapping set"
)]
#[case::no_selector(
    r#"{"mappings":{"dynamic_templates":[{"t":{"mapping":{"type":"keyword"},"unmatch":"b"}}]}}"#,
    "template must have match, path_match or match_mapping_type set {unmatch=b, mapping={type=keyword}}"
)]
#[case::unknown_parameter(
    r#"{"mappings":{"dynamic_templates":[{"t":{"match":"a","foo":1,"mapping":{}}}]}}"#,
    "Failed to parse mapping [_doc]: Illegal dynamic template parameter: [foo]"
)]
#[case::unknown_type(
    r#"{"mappings":{"dynamic_templates":[{"t":{"match_mapping_type":"number","mapping":{}}}]}}"#,
    "Failed to parse mapping [_doc]: No field type matched on [number], possible values are [object, string, long, double, boolean, date, binary, knn_vector]"
)]
#[case::unknown_pattern(
    r#"{"mappings":{"dynamic_templates":[{"t":{"match":"a","match_pattern":"glob","mapping":{}}}]}}"#,
    "Failed to parse mapping [_doc]: No matching pattern matched on [glob]"
)]
#[case::invalid_regex(
    r#"{"mappings":{"dynamic_templates":[{"t":{"match":"(","match_pattern":"regex","mapping":{}}}]}}"#,
    "Failed to parse mapping [_doc]: Pattern [(] of type [regex] is invalid. Cannot create dynamic template [t]."
)]
#[case::unnamed(
    r#"{"mappings":{"dynamic_templates":[{}]}}"#,
    "A dynamic template must be defined with a name"
)]
#[case::not_an_array(
    r#"{"mappings":{"dynamic_templates":{"t":{"match":"a","mapping":{}}}}}"#,
    "Dynamic template syntax error. An array of named objects is expected."
)]
#[tokio::test]
async fn bad_templates_are_refused(#[case] body: &str, #[case] reason: &str) {
    let root_cause = refused_create_root_cause("bad-template", body).await;

    assert_eq!(root_cause.error_type, "mapper_parsing_exception", "{body}");
    assert_eq!(root_cause.reason, reason);
}

#[tokio::test]
async fn index_templates_merge_dynamic_templates_by_name() {
    let name = unique_name("templates-composed");
    let named = |template: &str, field: &str, kind: &str| json!({ template: {"match": field, "mapping": {"type": kind}} });
    let component = format!("{name}-component");
    let body = json!({"template": {"mappings": {"dynamic_templates": [
        named("a", "a", "keyword"), named("b", "b", "keyword"),
    ]}}});
    ok(
        "PUT",
        &format!("/_component_template/{component}"),
        Some(&body.to_string()),
    )
    .await;
    let body = json!({"index_patterns": [format!("{name}*")], "composed_of": [component], "template": {"mappings": {
        "dynamic_templates": [named("c", "c", "keyword"), named("a", "a2", "long")],
    }}});
    ok(
        "PUT",
        &format!("/_index_template/{name}"),
        Some(&body.to_string()),
    )
    .await;
    let own = json!({"mappings": {"dynamic_templates": [named("d", "d", "keyword")]}});

    let (status, answer) = call("PUT", &format!("/{name}-1"), Some(&own.to_string())).await;
    let mapping = ok("GET", &format!("/{name}-1/_mapping"), None).await;

    delete_index_quietly(&format!("{name}-1")).await;
    call("DELETE", &format!("/_index_template/{name}"), None).await;
    call("DELETE", &format!("/_component_template/{component}"), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        mapping[format!("{name}-1")]["mappings"]["dynamic_templates"],
        json!([
            named("a", "a2", "long"),
            named("b", "b", "keyword"),
            named("c", "c", "keyword"),
            named("d", "d", "keyword"),
        ])
    );
}
