//! Explicit `mappings` in `PUT /{index}` where Edgewit is narrower than OpenSearch (spec §4).
//!
//! OpenSearch accepts all of these. Edgewit refuses them with a mapper error of its own, so a client learns why; as
//! for every mapping error, `root_cause[0].reason` carries the message and `error.reason` wraps it like OpenSearch.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, get_index, put_index, unique_name},
    rejection::refused_create_root_cause,
};

/// Edgewit's mapping model has `dynamic` at the root only (ADR 0005), so on a field it is an unknown parameter.
#[tokio::test]
async fn create_rejects_dynamic_on_object_field() {
    let body = r#"{"mappings":{"properties":{"o":{"dynamic":"false","properties":{"x":{"type":"long"}}}}}}"#;

    let root_cause = refused_create_root_cause("object-dynamic", body).await;

    assert_eq!(root_cause.error_type, "mapper_parsing_exception");
    assert_eq!(
        root_cause.reason,
        "unknown parameter [dynamic] on mapper [o] of type [object]"
    );
}

#[rstest]
#[case::dynamic_true(
    r#"{"mappings":{"dynamic":true}}"#,
    "dynamic [true] is not supported by Edgewit; use [strict] or [false]"
)]
#[case::text(
    r#"{"mappings":{"properties":{"msg":{"type":"text"}}}}"#,
    "type [text] on field [msg] is not supported by Edgewit yet"
)]
#[case::ip(
    r#"{"mappings":{"properties":{"addr":{"type":"ip"}}}}"#,
    "type [ip] on field [addr] is not supported by Edgewit"
)]
#[case::nested(
    r#"{"mappings":{"properties":{"addr":{"type":"nested"}}}}"#,
    "type [nested] on field [addr] is not supported by Edgewit"
)]
#[case::geo_point(
    r#"{"mappings":{"properties":{"addr":{"type":"geo_point"}}}}"#,
    "type [geo_point] on field [addr] is not supported by Edgewit"
)]
#[tokio::test]
async fn create_rejects_unsupported_mapping(#[case] body: &str, #[case] reason: &str) {
    let root_cause = refused_create_root_cause("mapping-unsupported", body).await;

    assert_eq!(root_cause.error_type, "mapper_parsing_exception", "{body}");
    assert_eq!(root_cause.reason, reason, "{body}");
}

#[tokio::test]
async fn create_accepts_dynamic_false() {
    let name = unique_name("dynamic-false");

    let response = put_index(&name, Some(&json!({"mappings": {"dynamic": false}}))).await;
    let status = response.status();
    let acknowledgement: Value = response.json().await.unwrap();
    let index = get_index(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{acknowledgement}");
    assert_eq!(index["mappings"]["dynamic"], "false", "{index}");
}
