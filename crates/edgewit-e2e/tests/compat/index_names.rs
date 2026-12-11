//! `PUT /{index}` checks the name against OpenSearch's rules first (spec §4).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//!
//! `.` and `..` are pinned in the Edgewit suite and in core's unit tests: an HTTP client resolves `/%2E` as a dot
//! segment before sending it, so only a raw socket can ask for them.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::index::delete_index_quietly;
use edgewit_e2e::base_url;

const CHARS: &str = r#"must not contain the following characters [ , ", *, \, <, |, ,, >, /, ?]"#;

/// `PUT /{encoded}` with a green body. Returns the status and the body.
async fn put(encoded: &str) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .put(format!("{}/{encoded}", base_url()))
        .json(&json!({"settings": {"number_of_replicas": 0}}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

/// `None`: only the end of the reason is pinned (the name itself is long).
#[rstest]
#[case::uppercase("Logs", "Logs", "must be lowercase")]
#[case::underscore("_x", "_x", "must not start with '_', '-', or '+'")]
#[case::dash("-x", "-x", "must not start with '_', '-', or '+'")]
#[case::plus("+x", "+x", "must not start with '_', '-', or '+'")]
#[case::comma("a,b", "a,b", CHARS)]
#[case::star("a*", "a*", CHARS)]
#[case::question("a%3Fb", "a?b", CHARS)]
#[case::quote("a%22b", "a\"b", CHARS)]
#[case::less("a%3Cb", "a<b", CHARS)]
#[case::greater("a%3Eb", "a>b", CHARS)]
#[case::pipe("a%7Cb", "a|b", CHARS)]
#[case::backslash("a%5Cb", "a\\b", CHARS)]
#[case::space("a%20b", "a b", CHARS)]
#[case::hash("a%23b", "a#b", "must not contain '#'")]
#[case::colon("a:b", "a:b", "must not contain ':'")]
#[tokio::test]
async fn create_rejects_invalid_name(#[case] encoded: &str, #[case] name: &str, #[case] why: &str) {
    let (status, body) = put(encoded).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
    assert_eq!(
        body["error"]["type"], "invalid_index_name_exception",
        "{body}"
    );
    assert_eq!(
        body["error"]["reason"],
        format!("Invalid index name [{name}], {why}")
    );
    assert_eq!(body["error"]["index"], name, "{body}");
}

#[rstest]
#[case::ascii("a".repeat(256))]
#[case::multi_byte("%C3%A9".repeat(128))]
#[tokio::test]
async fn create_rejects_too_long_name(#[case] encoded: String) {
    let (status, body) = put(&encoded).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"]["type"], "invalid_index_name_exception",
        "{body}"
    );
    let reason = body["error"]["reason"].as_str().unwrap_or_default();
    assert!(
        reason.ends_with("index name is too long, (256 > 255)"),
        "{reason}"
    );
}

#[rstest]
#[case::max_ascii("a".repeat(255))]
#[case::max_multi_byte(format!("{}a", "%C3%A9".repeat(127)))]
#[case::punctuation("a-b_c.d".to_owned())]
#[case::plus_inside("a+b".to_owned())]
#[case::leading_digit("1x".to_owned())]
#[tokio::test]
async fn create_accepts_edge_case_name(#[case] encoded: String) {
    delete_index_quietly(&encoded).await;

    let (status, body) = put(&encoded).await;
    let head = reqwest::Client::new()
        .head(format!("{}/{encoded}", base_url()))
        .send()
        .await
        .unwrap()
        .status();

    delete_index_quietly(&encoded).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["acknowledged"], true);
    assert_eq!(head, StatusCode::OK);
}
