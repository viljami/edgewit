//! HTTP helpers shared by the e2e test binaries.

use edgewit_e2e::{base_url, client};
use reqwest::{Response, header::CONTENT_TYPE};

/// `GET` on `path_and_query` of the server under test.
pub async fn get(path_and_query: &str) -> Response {
    client()
        .get(format!("{}{path_and_query}", base_url()))
        .send()
        .await
        .unwrap()
}

pub fn assert_json_content_type(response: &Response) {
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(
        content_type.starts_with("application/json"),
        "Content-Type was {content_type:?}"
    );
}
