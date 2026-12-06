//! `PUT /{index}` and `GET /{index}` as Edgewit answers them.
//!
//! Edgewit-only: a new index's mappings are `{"dynamic":"strict"}` (spec §4, the default is visible) where OpenSearch
//! shows `{}`, the uuid and creation date are Edgewit's own, and spec §4 limits the create body beyond OpenSearch.

use std::time::{SystemTime, UNIX_EPOCH};

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    rejection::refused_create,
    response::get,
    snapshot::redacting,
};

/// Values that change per index or per run; AC10 asserts them explicitly.
const PER_INDEX_FIELDS: &[&str] = &[
    ".settings.index.creation_date",
    ".settings.index.provided_name",
    ".settings.index.uuid",
];

/// `PUT /{name}` without a body; panics unless it is acknowledged.
async fn create(name: &str) {
    assert_eq!(put_index(name, None).await.status(), StatusCode::OK);
}

/// The value of `name` in the `GET /{name}` body, after checking that the body holds that one index only.
async fn get_index(name: &str) -> Value {
    let response = get(&format!("/{name}")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    let indices = body
        .as_object()
        .unwrap_or_else(|| panic!("GET body is not an object: {body}"));
    assert_eq!(
        indices.keys().collect::<Vec<_>>(),
        [name],
        "indices in {body}"
    );
    body[name].clone()
}

fn index_setting<'a>(index: &'a Value, pointer: &str) -> &'a str {
    index
        .pointer(&format!("/settings/index{pointer}"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("settings.index{pointer} is not a string in {index}"))
}

fn now_millis() -> u64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    u64::try_from(millis).unwrap()
}

fn is_url_safe_base64_uuid(uuid: &str) -> bool {
    uuid.len() == 22
        && uuid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[tokio::test]
async fn t040_ac6_put_without_body_creates_empty_strict_index() {
    let name = unique_name("t040-ac6");

    let response = put_index(&name, None).await;

    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body,
        json!({"acknowledged": true, "shards_acknowledged": true, "index": name})
    );
    let index = get_index(&name).await;
    delete_index_quietly(&name).await;
    assert_eq!(index["mappings"], json!({"dynamic": "strict"}));
    assert_eq!(index["aliases"], json!({}));
    assert_eq!(index_setting(&index, "/number_of_replicas"), "1");
    assert_eq!(index_setting(&index, "/number_of_shards"), "1");
    redacting(PER_INDEX_FIELDS).bind(|| {
        assert_json_snapshot!(index, @r#"
            {
              "aliases": {},
              "mappings": {
                "dynamic": "strict"
              },
              "settings": {
                "index": {
                  "creation_date": "[string]",
                  "number_of_replicas": "1",
                  "number_of_shards": "1",
                  "provided_name": "[string]",
                  "replication": {
                    "type": "DOCUMENT"
                  },
                  "uuid": "[string]",
                  "version": {
                    "created": "137317927"
                  }
                }
              }
            }
        "#);
    });
}

#[tokio::test]
async fn t040_ac10_get_shows_index_identity_settings() {
    let first = unique_name("t040-ac10");
    let second = unique_name("t040-ac10");
    create(&first).await;
    create(&second).await;

    let index = get_index(&first).await;
    let again = get_index(&first).await;
    let other = get_index(&second).await;

    delete_index_quietly(&first).await;
    delete_index_quietly(&second).await;
    assert_eq!(index_setting(&index, "/version/created"), "137317927");
    assert_eq!(index_setting(&index, "/provided_name"), first);
    assert_eq!(index_setting(&index, "/replication/type"), "DOCUMENT");
    let uuid = index_setting(&index, "/uuid");
    assert!(is_url_safe_base64_uuid(uuid), "uuid {uuid:?}");
    assert_ne!(uuid, index_setting(&other, "/uuid"));
    let creation_date = index_setting(&index, "/creation_date");
    assert!(
        !creation_date.is_empty() && creation_date.bytes().all(|b| b.is_ascii_digit()),
        "creation_date {creation_date:?}"
    );
    let created: u64 = creation_date.parse().unwrap();
    assert!(
        now_millis().abs_diff(created) <= 60_000,
        "creation_date {created} is not within 60 s of now"
    );
    assert_eq!(index_setting(&again, "/creation_date"), creation_date);
}

/// Spec §4: bodies OpenSearch accepts but Edgewit refuses (one shard, no replicas beyond 1, no aliases).
#[rstest]
#[case::a_two_shards(
    r#"{"settings":{"number_of_shards":2}}"#,
    "Edgewit supports exactly one shard per index: [index.number_of_shards] must be 1, got [2]"
)]
#[case::f_non_empty_aliases(r#"{"aliases":{"a":{}}}"#, "aliases are not supported by Edgewit")]
#[case::h_two_replicas(
    r#"{"settings":{"number_of_replicas":2}}"#,
    "Edgewit supports [index.number_of_replicas] 0 or 1, got [2]"
)]
#[tokio::test]
async fn t040_ac5_create_body_beyond_edgewit_is_refused(#[case] body: &str, #[case] reason: &str) {
    let refusal = refused_create("t040-ac5", body).await;

    assert_eq!(refusal.error_type, "illegal_argument_exception", "{body}");
    assert_eq!(refusal.reason, reason, "{body}");
}

#[rstest]
#[case::b_empty_aliases(json!({"aliases": {}}), "/aliases", json!({}))]
#[case::c_one_replica(
    json!({"settings": {"number_of_replicas": 1}}),
    "/settings/index/number_of_replicas",
    json!("1")
)]
#[tokio::test]
async fn t040_ac6_create_body_within_edgewit_is_accepted(
    #[case] body: Value,
    #[case] pointer: &str,
    #[case] expected: Value,
) {
    let name = unique_name("t040-ac6");

    let response = put_index(&name, Some(&body)).await;

    let status = response.status();
    let acknowledgement: Value = response.json().await.unwrap();
    let index = get_index(&name).await;
    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{body} -> {acknowledgement}");
    assert_eq!(
        acknowledgement,
        json!({"acknowledged": true, "shards_acknowledged": true, "index": name})
    );
    assert_eq!(index.pointer(pointer), Some(&expected), "{index}");
}
