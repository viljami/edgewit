//! `GET` and `PUT /{index}/_mapping`: reading mappings and adding fields, over multi-target expressions.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-mapping/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/put-mapping/>
//!
//! Field-level assertions only: OpenSearch's `GET _mapping` leaves `dynamic` out when the client never set it, while
//! Edgewit always shows it (spec §4, documented divergence).

use reqwest::{Response, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    response::get,
};
use edgewit_e2e::base_url;

/// The AC13 index's mappings: a keyword, a date and an object with a long.
fn ac13_mappings() -> Value {
    json!({"properties": {
        "lvl": {"type": "keyword"},
        "ts": {"type": "date"},
        "o": {"properties": {"x": {"type": "long"}}}
    }})
}

async fn create(name: &str, mappings: Value) {
    let body = json!({"settings": {"number_of_replicas": 0}, "mappings": mappings});
    let response = put_index(name, Some(&body)).await;
    assert_eq!(response.status(), StatusCode::OK, "PUT /{name}");
}

async fn put_mapping(expr: &str, body: &Value) -> Response {
    reqwest::Client::new()
        .put(format!("{}/{expr}/_mapping", base_url()))
        .json(body)
        .send()
        .await
        .unwrap()
}

/// `GET /{expr}/_mapping`: the status and the body.
async fn get_mapping(expr: &str) -> (StatusCode, Value) {
    let response = get(&format!("/{expr}/_mapping")).await;
    let status = response.status();
    (status, response.json().await.unwrap())
}

/// The `properties` of one index's mappings, after checking that `GET` succeeds.
async fn properties(name: &str) -> Value {
    let (status, body) = get_mapping(name).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body[name]["mappings"]["properties"].clone()
}

async fn status_and_body(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn put_mapping_adds_fields_at_any_depth() {
    let name = unique_name("mapping-add");
    create(&name, ac13_mappings()).await;
    let update = json!({"properties": {
        "host": {"type": "keyword"},
        "o": {"properties": {"y": {"type": "boolean"}}}
    }});

    let (status, body) = status_and_body(put_mapping(&name, &update).await).await;
    let properties = properties(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"acknowledged": true}));
    assert_eq!(
        properties,
        json!({
            "host": {"type": "keyword"},
            "lvl": {"type": "keyword"},
            "o": {"properties": {"x": {"type": "long"}, "y": {"type": "boolean"}}},
            "ts": {"type": "date"}
        })
    );
}

/// Each refused update leaves the mapping as it was. `None`: only the prefix of the reason is pinned.
#[rstest]
#[case::type_change(
    json!({"properties": {"lvl": {"type": "long"}}}),
    "illegal_argument_exception",
    "mapper [lvl] cannot be changed from type [keyword] to [long]",
    true
)]
#[case::date_format_change(
    json!({"properties": {"ts": {"type": "date", "format": "epoch_millis"}}}),
    "illegal_argument_exception",
    "Cannot update parameter [format]",
    false
)]
#[case::unknown_root_key(
    json!({"foo": 1}),
    "mapper_parsing_exception",
    "Root mapping definition has unsupported parameters",
    false
)]
#[case::object_to_leaf(
    json!({"properties": {"o": {"type": "keyword"}}}),
    "illegal_argument_exception",
    "can't merge a non object mapping [o] with an object mapping",
    true
)]
#[case::leaf_to_object(
    json!({"properties": {"lvl": {"properties": {"x": {"type": "long"}}}}}),
    "illegal_argument_exception",
    "can't merge a non object mapping [lvl] with an object mapping",
    true
)]
#[tokio::test]
async fn put_mapping_rejects_conflicts(
    #[case] update: Value,
    #[case] error_type: &str,
    #[case] reason: &str,
    #[case] exact: bool,
) {
    let name = unique_name("mapping-conflict");
    create(&name, ac13_mappings()).await;
    let before = properties(&name).await;

    let (status, body) = status_and_body(put_mapping(&name, &update).await).await;
    let after = properties(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["type"], error_type, "{body}");
    let actual = body["error"]["reason"].as_str().unwrap_or_default();
    if exact {
        assert_eq!(actual, reason, "{body}");
    } else {
        assert!(actual.contains(reason), "{body}");
    }
    assert_eq!(after, before, "mapping changed by {update}");
}

#[rstest]
#[case::identical_field(json!({"properties": {"lvl": {"type": "keyword"}}}))]
#[case::dynamic_false(json!({"dynamic": false}))]
#[tokio::test]
async fn put_mapping_accepts_identical_fields_and_dynamic(#[case] update: Value) {
    let name = unique_name("mapping-same");
    create(&name, ac13_mappings()).await;
    let before = properties(&name).await;

    let (status, body) = status_and_body(put_mapping(&name, &update).await).await;
    let (_, mapping) = get_mapping(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"acknowledged": true}));
    assert_eq!(mapping[&name]["mappings"]["properties"], before);
    if update.get("dynamic").is_some() {
        assert_eq!(mapping[&name]["mappings"]["dynamic"], "false", "{mapping}");
    }
}

#[tokio::test]
async fn mapping_resolves_lists_and_wildcards() {
    let prefix = unique_name("mapping-multi");
    let [a, b] = ["a", "b"].map(|suffix| format!("{prefix}-{suffix}"));
    let missing = format!("{prefix}-missing");
    create(&a, json!({"properties": {"x": {"type": "long"}}})).await;
    create(&b, json!({"properties": {"y": {"type": "keyword"}}})).await;
    let short = json!({"properties": {"z": {"type": "short"}}});

    let glob = get_mapping(&format!("{prefix}-*")).await;
    let list = get_mapping(&format!("{a},{b}")).await;
    let nothing = get_mapping(&format!("{prefix}-zzz*")).await;
    let absent = get_mapping(&missing).await;
    let put_glob = status_and_body(put_mapping(&format!("{prefix}-*"), &short).await).await;
    let put_absent = status_and_body(put_mapping(&missing, &short).await).await;
    let z = [
        properties(&a).await["z"].clone(),
        properties(&b).await["z"].clone(),
    ];

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    for (status, body) in [&glob, &list] {
        assert_eq!(*status, StatusCode::OK, "{body}");
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(keys, [&a, &b], "{body}");
        assert_eq!(body[&a]["mappings"]["properties"]["x"]["type"], "long");
        assert_eq!(body[&b]["mappings"]["properties"]["y"]["type"], "keyword");
    }
    assert_eq!(nothing, (StatusCode::OK, json!({})));
    for (status, body) in [&absent, &put_absent] {
        assert_eq!(*status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["type"], "index_not_found_exception", "{body}");
    }
    assert_eq!(put_glob, (StatusCode::OK, json!({"acknowledged": true})));
    assert_eq!(z, [json!({"type": "short"}), json!({"type": "short"})]);
}
