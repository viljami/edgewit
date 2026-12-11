//! `PUT /.` and `PUT /..` are refused like OpenSearch does. A raw socket sends them: an HTTP client would resolve
//! the dot segments away.

use rstest::rstest;
use serde_json::Value;

use crate::raw_http::send_raw;

#[rstest]
#[case::dot("%2E", ".")]
#[case::dot_dot("%2E%2E", "..")]
#[tokio::test]
async fn create_rejects_dot_names(#[case] encoded: &str, #[case] name: &str) {
    let response = send_raw(&format!("PUT /{encoded} HTTP/1.1")).await;

    assert_eq!(response.status, 400);
    let body: Value = serde_json::from_slice(&response.body).unwrap();
    assert_eq!(
        body["error"]["type"], "invalid_index_name_exception",
        "{body}"
    );
    assert_eq!(
        body["error"]["reason"],
        format!("Invalid index name [{name}], must not be '.' or '..'")
    );
}
