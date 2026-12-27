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
    rejection::refused_create_root_cause,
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
async fn create_without_body_makes_empty_index() {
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
    assert_eq!(index["mappings"], json!({}));
    assert_eq!(index["aliases"], json!({}));
    assert_eq!(index_setting(&index, "/number_of_replicas"), "1");
    assert_eq!(index_setting(&index, "/number_of_shards"), "1");
    redacting(PER_INDEX_FIELDS).bind(|| {
        assert_json_snapshot!(index, @r#"
            {
              "aliases": {},
              "mappings": {},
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

/// Spec §3: bodies OpenSearch accepts but Edgewit refuses (it has no second copy of a document for recovery).
#[rstest]
#[case::recovery_source(r#"{"mappings":{"_source":{"recovery_source_enabled":false}}}"#)]
#[case::recovery_excludes(r#"{"mappings":{"_source":{"recovery_source_excludes":["a"]}}}"#)]
#[tokio::test]
async fn create_rejects_body_beyond_edgewit_limits(#[case] body: &str) {
    let refusal = refused_create_root_cause("beyond-limits", body).await;

    assert_eq!(refusal.error_type, "mapper_parsing_exception", "{body}");
    let why = "of [_source]: it always keeps the whole document for recovery";
    assert!(refusal.reason.contains(why), "{}", refusal.reason);
}

#[rstest]
#[case::empty_aliases(json!({"aliases": {}}), "/aliases", json!({}))]
#[case::one_replica(
    json!({"settings": {"number_of_replicas": 1}}),
    "/settings/index/number_of_replicas",
    json!("1")
)]
#[case::two_replicas(
    json!({"settings": {"number_of_replicas": 2}}),
    "/settings/index/number_of_replicas",
    json!("2")
)]
#[case::three_shards(
    json!({"settings": {"number_of_shards": 3}}),
    "/settings/index/number_of_shards",
    json!("3")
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
