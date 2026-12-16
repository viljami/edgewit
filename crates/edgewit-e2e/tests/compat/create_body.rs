//! `PUT /{index}` with a body: the settings forms OpenSearch accepts, and its 400s for what it refuses.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//!
//! Only `settings` is snapshotted from `GET /{index}`: Edgewit shows `"dynamic":"strict"` in `mappings` where
//! OpenSearch shows `{}` (spec §4, visible default).

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use edgewit_testkit_snapshot::redacting;

use crate::{
    index::{assert_fresh_index_identity, delete_index_quietly, get_index, put_index, unique_name},
    rejection::refused_create,
};

/// `settings.index` of a fresh index created with `body`, after checking the create was acknowledged and the index
/// has its own identity settings.
async fn created_index_settings(body: &Value) -> Value {
    let name = unique_name("create-settings");

    let response = put_index(&name, Some(body)).await;

    let status = response.status();
    let acknowledgement: Value = response.json().await.unwrap();
    let got = get_index(&name).await;
    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{body} -> {acknowledgement}");
    assert_eq!(
        acknowledgement,
        json!({"acknowledged": true, "shards_acknowledged": true, "index": name})
    );
    assert_fresh_index_identity(&got, &name);
    got["settings"]["index"].clone()
}

#[tokio::test]
async fn create_accepts_settings_in_plain_nested_and_prefixed_form() {
    let plain = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    let nested =
        json!({"settings": {"index": {"number_of_shards": "1", "number_of_replicas": "0"}}});
    let prefixed =
        json!({"settings": {"index.number_of_replicas": 0, "index.refresh_interval": "5s"}});

    let mut settings = Vec::new();
    for body in [&plain, &nested, &prefixed] {
        settings.push(created_index_settings(body).await);
    }

    for index in &settings {
        assert_eq!(index["number_of_shards"], "1", "{index}");
        assert_eq!(index["number_of_replicas"], "0", "{index}");
    }
    assert_eq!(settings[2]["refresh_interval"], "5s");
    redacting(&["[].creation_date", "[].provided_name", "[].uuid"]).bind(|| {
        assert_json_snapshot!(settings);
    });
}

/// What the test knows of OpenSearch's `error.reason`.
enum Reason {
    Exact(&'static str),
    StartsWith(&'static str),
    /// The task names only the type; the reason quotes the JSON parser's own message.
    Unspecified,
}

#[rstest]
#[case::unknown_setting(
    r#"{"settings":{"foo":1}}"#,
    "settings_exception",
    Reason::StartsWith("unknown setting [index.foo]")
)]
#[case::unknown_top_level_key(
    r#"{"foo":{}}"#,
    "parse_exception",
    Reason::Exact("unknown key [foo] for create index")
)]
#[case::zero_shards(
    r#"{"settings":{"number_of_shards":0}}"#,
    "illegal_argument_exception",
    Reason::Exact("Failed to parse value [0] for setting [index.number_of_shards] must be >= 1")
)]
#[case::too_many_shards(
    r#"{"settings":{"number_of_shards":1025}}"#,
    "illegal_argument_exception",
    Reason::Exact(
        "Failed to parse value [1025] for setting [index.number_of_shards] must be <= 1024"
    )
)]
#[case::invalid_json("{not json", "parse_exception", Reason::Unspecified)]
#[tokio::test]
async fn create_rejects_invalid_body(
    #[case] body: &str,
    #[case] error_type: &str,
    #[case] reason: Reason,
) {
    let refusal = refused_create("create-rejected", body).await;

    assert_eq!(refusal.error_type, error_type, "{body}");
    match reason {
        Reason::Exact(expected) => assert_eq!(refusal.reason, expected, "{body}"),
        Reason::StartsWith(prefix) => assert!(
            refusal.reason.starts_with(prefix),
            "{body}: reason {:?}",
            refusal.reason
        ),
        Reason::Unspecified => {}
    }
}
