//! `_search` and `_count` behavior the oracle transcripts do not pin.
//!
//! Documented divergence (spec §1, ADR 0008): a body that is not JSON gets `json_parse_exception` with Edgewit's own
//! wording; OpenSearch copies its JSON parser's message, which names Java internals.

use edgewit_e2e::base_url;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, put_index, unique_name};

async fn send(method: Method, path: &str, body: String) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .request(method, format!("{}{path}", base_url()))
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn a_body_that_is_not_json_is_refused() {
    let index = unique_name("search-not-json");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);

    for path in [format!("/{index}/_search"), format!("/{index}/_count")] {
        let (status, body) = send(Method::POST, &path, "{not json".to_owned()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
        assert_eq!(body["error"]["type"], "json_parse_exception", "{path}");
    }
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn search_sees_only_refreshed_documents() {
    let index = unique_name("search-refresh");
    // Never refreshed on a timer, so only the explicit refresh makes the document visible.
    let mapping = json!({
        "settings": {"index.refresh_interval": "-1"},
        "mappings": {"properties": {"k": {"type": "keyword"}}}
    });
    assert_eq!(
        put_index(&index, Some(&mapping)).await.status(),
        StatusCode::OK
    );
    let (status, _) = send(
        Method::PUT,
        &format!("/{index}/_doc/1"),
        json!({"k": "a"}).to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let count_path = format!("/{index}/_count");
    let count = || send(Method::GET, &count_path, String::new());

    let (_, before) = count().await;
    send(Method::POST, &format!("/{index}/_refresh"), String::new()).await;
    let (_, after) = count().await;

    assert_eq!(
        (before["count"].clone(), after["count"].clone()),
        (json!(0), json!(1))
    );
    delete_index_quietly(&index).await;
}
