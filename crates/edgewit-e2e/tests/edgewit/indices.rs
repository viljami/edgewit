//! `PUT /{index}` and `GET /{index}` as Edgewit answers them.
//!
//! Edgewit-only: a new index's mappings are `{"dynamic":"strict"}` (spec §4, the default is visible) where OpenSearch
//! shows `{}`, the uuid and creation date are Edgewit's own, and spec §4 limits the create body beyond OpenSearch.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use edgewit_testkit_snapshot::redacting;

use crate::{
    index::{
        assert_fresh_index_identity, delete_index_quietly, get_index, index_setting, put_index,
        unique_name,
    },
    rejection::refused_create,
};

/// Values that change per index or per run; `get_shows_index_identity_settings` asserts them explicitly.
const PER_INDEX_FIELDS: &[&str] = &[
    ".settings.index.creation_date",
    ".settings.index.provided_name",
    ".settings.index.uuid",
];

/// `PUT /{name}` without a body; panics unless it is acknowledged.
async fn create(name: &str) {
    assert_eq!(put_index(name, None).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn create_without_body_makes_empty_strict_index() {
    let name = unique_name("create");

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
async fn get_shows_index_identity_settings() {
    let first = unique_name("identity");
    let second = unique_name("identity");
    create(&first).await;
    create(&second).await;

    let index = get_index(&first).await;
    let again = get_index(&first).await;
    let other = get_index(&second).await;

    delete_index_quietly(&first).await;
    delete_index_quietly(&second).await;
    assert_fresh_index_identity(&index, &first);
    assert_eq!(index_setting(&index, "/version/created"), "137317927");
    assert_ne!(
        index_setting(&index, "/uuid"),
        index_setting(&other, "/uuid")
    );
    assert_eq!(
        index_setting(&again, "/creation_date"),
        index_setting(&index, "/creation_date")
    );
}

/// Spec §4: bodies OpenSearch accepts but Edgewit refuses (one shard, no replicas beyond 1, no alias routing).
#[rstest]
#[case::two_shards(
    r#"{"settings":{"number_of_shards":2}}"#,
    "Edgewit supports exactly one shard per index: [index.number_of_shards] must be 1, got [2]"
)]
#[case::alias_routing(
    r#"{"aliases":{"a":{"routing":"1"}}}"#,
    "alias setting [routing] is not supported by Edgewit"
)]
#[case::two_replicas(
    r#"{"settings":{"number_of_replicas":2}}"#,
    "Edgewit supports [index.number_of_replicas] 0 or 1, got [2]"
)]
#[tokio::test]
async fn create_rejects_body_beyond_edgewit_limits(#[case] body: &str, #[case] reason: &str) {
    let refusal = refused_create("beyond-limits", body).await;

    assert_eq!(refusal.error_type, "illegal_argument_exception", "{body}");
    assert_eq!(refusal.reason, reason, "{body}");
}

#[rstest]
#[case::empty_aliases(json!({"aliases": {}}), "/aliases", json!({}))]
#[case::one_replica(
    json!({"settings": {"number_of_replicas": 1}}),
    "/settings/index/number_of_replicas",
    json!("1")
)]
#[tokio::test]
async fn create_accepts_body_within_edgewit_limits(
    #[case] body: Value,
    #[case] pointer: &str,
    #[case] expected: Value,
) {
    let name = unique_name("create");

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
