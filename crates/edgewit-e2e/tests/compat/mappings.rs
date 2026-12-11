//! `PUT /{index}` with explicit `mappings`, and how `GET /{index}` shows them.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-index/>
//!
//! The mappings are asserted whole with `assert_eq!` rather than snapshotted: the expected value is short and fully
//! specified, and the settings around it are pinned by `create_body` and `assert_fresh_index_identity`.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{
        assert_fresh_index_identity, delete_index_quietly, get_index, index_setting, put_index,
        unique_name,
    },
    rejection::refused_create_root_cause,
};

/// Every supported field type once, an object field with `properties` among them.
fn supported_properties() -> Value {
    json!({
        "ts": {"type": "date"},
        "lvl": {"type": "keyword"},
        "n": {"type": "long"},
        "i": {"type": "integer"},
        "s": {"type": "short"},
        "b": {"type": "byte"},
        "d": {"type": "double"},
        "f": {"type": "float"},
        "ok": {"type": "boolean"},
        "o": {"type": "object", "properties": {"x": {"type": "keyword"}}}
    })
}

/// The create body with every supported field type and `dynamic: strict`. No replicas, so the single-node oracle
/// stays green.
fn body_with_supported_types() -> Value {
    json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": supported_properties()}
    })
}

/// `PUT /{name}` with [`body_with_supported_types`] under a fresh name. Returns the name, the status and the body.
async fn create_with_supported_types() -> (String, StatusCode, Value) {
    let name = unique_name("mappings");
    let body = body_with_supported_types();

    let response = put_index(&name, Some(&body)).await;

    let status = response.status();
    let acknowledgement: Value = response.json().await.unwrap();
    (name, status, acknowledgement)
}

#[tokio::test]
async fn create_accepts_supported_field_types() {
    let (name, status, acknowledgement) = create_with_supported_types().await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{acknowledgement}");
    assert_eq!(
        acknowledgement,
        json!({"acknowledged": true, "shards_acknowledged": true, "index": name})
    );
}

/// OpenSearch shows an object field without `"type":"object"`, and `dynamic` as a string.
#[tokio::test]
async fn get_shows_explicit_mappings() {
    let (name, status, acknowledgement) = create_with_supported_types().await;
    assert_eq!(status, StatusCode::OK, "{acknowledgement}");

    let index = get_index(&name).await;

    delete_index_quietly(&name).await;
    let keys: Vec<&String> = index
        .as_object()
        .unwrap_or_else(|| panic!("index value is not an object: {index}"))
        .keys()
        .collect();
    assert_eq!(keys, ["aliases", "mappings", "settings"], "{index}");
    assert_eq!(index["aliases"], json!({}));
    let mut properties = supported_properties();
    properties["o"] = json!({"properties": {"x": {"type": "keyword"}}});
    assert_eq!(
        index["mappings"],
        json!({"dynamic": "strict", "properties": properties})
    );
    assert_eq!(index_setting(&index, "/number_of_shards"), "1");
    assert_eq!(index_setting(&index, "/number_of_replicas"), "0");
    assert_fresh_index_identity(&index, &name);
}

/// OpenSearch stores a dotted field name as objects, and GET shows them nested.
#[tokio::test]
async fn get_expands_dotted_field_names() {
    let name = unique_name("dotted");
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {"a.b": {"type": "keyword"}, "a.c": {"type": "long"}}}
    });

    let response = put_index(&name, Some(&body)).await;
    let status = response.status();
    let index = get_index(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        index["mappings"]["properties"],
        json!({"a": {"properties": {"b": {"type": "keyword"}, "c": {"type": "long"}}}})
    );
}

/// The mapper's own message is `root_cause[0].reason`; OpenSearch prefixes `error.reason` with
/// `Failed to parse mapping [_doc]: `, which the task does not pin. `None`: the task names only the type.
#[rstest]
#[case::unknown_field_parameter(
    r#"{"mappings":{"properties":{"f":{"type":"keyword","bogus":1}}}}"#,
    Some("unknown parameter [bogus] on mapper [f] of type [keyword]")
)]
#[case::unknown_field_type(
    r#"{"mappings":{"properties":{"f":{"type":"nope"}}}}"#,
    Some("No handler for type [nope] declared on field [f]")
)]
#[case::invalid_dynamic_value(r#"{"mappings":{"dynamic":"maybe"}}"#, None)]
#[tokio::test]
async fn create_rejects_invalid_mapping(#[case] body: &str, #[case] reason: Option<&str>) {
    let root_cause = refused_create_root_cause("mapping-rejected", body).await;

    assert_eq!(root_cause.error_type, "mapper_parsing_exception", "{body}");
    if let Some(reason) = reason {
        assert_eq!(root_cause.reason, reason, "{body}");
    }
}
