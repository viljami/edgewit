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

/// An object's own `dynamic` is kept (spec §4) and shown by `GET`, as OpenSearch shows it.
#[tokio::test]
async fn create_keeps_dynamic_on_object_field() {
    let name = unique_name("object-dynamic");
    let object = json!({"dynamic": "false", "properties": {"x": {"type": "long"}}});

    let response = put_index(
        &name,
        Some(&json!({"mappings": {"properties": {"o": object}}})),
    )
    .await;
    let status = response.status();
    let acknowledgement: Value = response.json().await.unwrap();
    let index = get_index(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{acknowledgement}");
    assert_eq!(index["mappings"]["properties"]["o"], object, "{index}");
}

#[rstest]
#[case::binary(
    r#"{"mappings":{"properties":{"addr":{"type":"binary"}}}}"#,
    "type [binary] on field [addr] is not supported by Edgewit"
)]
#[case::geo_shape(
    r#"{"mappings":{"properties":{"addr":{"type":"geo_shape"}}}}"#,
    "type [geo_shape] on field [addr] is not supported by Edgewit"
)]
#[case::wildcard(
    r#"{"mappings":{"properties":{"addr":{"type":"wildcard"}}}}"#,
    "type [wildcard] on field [addr] is not supported by Edgewit"
)]
#[case::opensearch_only_analyzer(
    r#"{"mappings":{"properties":{"t":{"type":"text","analyzer":"snowball"}}}}"#,
    "analyzer [snowball] is not supported by Edgewit"
)]
#[case::built_in_date_format(
    r#"{"mappings":{"properties":{"d":{"type":"date","format":"basic_date"}}}}"#,
    "date format [basic_date] on field [d] is not supported by Edgewit"
)]
#[case::date_pattern_letter(
    r#"{"mappings":{"properties":{"d":{"type":"date","format":"yyyy QQQ"}}}}"#,
    "date format [yyyy QQQ] on field [d] is not supported by Edgewit"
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

/// OpenSearch hides a format equal to its default (`strict_date_optional_time||epoch_millis`) and shows any other.
#[tokio::test]
async fn get_shows_date_format_unless_default() {
    let name = unique_name("date-format");
    let body = json!({"mappings": {"properties": {
        "t": {"type": "date", "format": "strict_date_optional_time||epoch_millis"},
        "u": {"type": "date", "format": "epoch_second"}
    }}});

    let response = put_index(&name, Some(&body)).await;
    let status = response.status();
    let index = get_index(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        index["mappings"]["properties"]["t"],
        json!({"type": "date"})
    );
    assert_eq!(
        index["mappings"]["properties"]["u"],
        json!({"type": "date", "format": "epoch_second"})
    );
}

/// `PUT /{index}/_mapping` refuses what `PUT /{index}` refuses, with the same messages, and changes nothing.
#[tokio::test]
async fn put_mapping_rejects_unsupported_mapping() {
    let name = unique_name("mapping-put-unsupported");
    assert_eq!(put_index(&name, None).await.status(), StatusCode::OK);
    let mapping_url = format!("{}/{name}/_mapping", edgewit_e2e::base_url());
    let before: Value = reqwest::get(&mapping_url)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cases = [
        (
            json!({"dynamic": "runtime"}),
            "Edgewit supports [dynamic] [strict], [false], [true], [strict_allow_templates] or [false_allow_templates], got [runtime]",
        ),
        (
            json!({"properties": {"m": {"type": "binary"}}}),
            "type [binary] on field [m] is not supported by Edgewit",
        ),
        (
            json!({"properties": {"q": {"type": "keyword", "copy_to": "z"}}}),
            "unknown parameter [copy_to] on mapper [q] of type [keyword]",
        ),
    ];

    let mut answers = Vec::new();
    for (update, _) in &cases {
        let response = reqwest::Client::new()
            .put(&mapping_url)
            .json(update)
            .send()
            .await
            .unwrap();
        let status = response.status();
        answers.push((status, response.json::<Value>().await.unwrap()));
    }
    let after: Value = reqwest::get(&mapping_url)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    delete_index_quietly(&name).await;
    assert_eq!(before[&name]["mappings"], json!({}), "{before}");
    for ((status, body), (update, reason)) in answers.iter().zip(&cases) {
        assert_eq!(*status, StatusCode::BAD_REQUEST, "{update}: {body}");
        assert_eq!(
            body["error"]["root_cause"][0]["type"],
            "mapper_parsing_exception"
        );
        assert_eq!(
            body["error"]["root_cause"][0]["reason"], *reason,
            "{update}"
        );
    }
    assert_eq!(after, before);
}
