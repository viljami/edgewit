//! Single-document APIs: index, create, get, check and delete a document.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-document/>
//!
//! Each test records its requests and responses as a [`Transcript`] snapshot, recorded from real OpenSearch.

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{response::get, transcript::Transcript};

/// The index every document test writes to: strict, no replicas, one field of each kind the tests need.
pub fn strict_index() -> Value {
    json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {
            "dynamic": "strict",
            "properties": {
                "title": {"type": "keyword"},
                "n": {"type": "long"},
                "meta": {"properties": {"a": {"type": "keyword"}, "b": {"type": "long"}}}
            }
        }
    })
}

#[tokio::test]
async fn index_get_and_delete_a_document() {
    let mut t = Transcript::create("docs-lifecycle", &strict_index()).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"a","n":1}"#))
        .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send("HEAD", "/{index}/_doc/1", None).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"b","n":2}"#))
        .await;
    t.send("POST", "/{index}/_doc/1", Some(r#"{"title":"c"}"#))
        .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send("GET", "/{index}/_doc/2", None).await;
    t.send("HEAD", "/{index}/_doc/2", None).await;
    t.send("DELETE", "/{index}/_doc/1", None).await;
    t.send("GET", "/{index}/_doc/1", None).await;
    t.send("DELETE", "/{index}/_doc/1", None).await;
    t.send("DELETE", "/{index}/_doc/3", None).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"d"}"#))
        .await;
    t.send("PUT", "/{index}/_doc/3", Some(r#"{"title":"e"}"#))
        .await;
    t.send("GET", "/{index}/_doc/3", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn writes_accept_a_timeout() {
    let mut t = Transcript::create("docs-timeout", &strict_index()).await;
    t.send(
        "PUT",
        "/{index}/_doc/1?timeout=30s",
        Some(r#"{"title":"a"}"#),
    )
    .await;
    t.send(
        "PUT",
        "/{index}/_create/2?timeout=1m",
        Some(r#"{"title":"b"}"#),
    )
    .await;
    t.send(
        "POST",
        "/{index}/_update/1?timeout=500ms",
        Some(r#"{"doc":{"n":1}}"#),
    )
    .await;
    t.send("DELETE", "/{index}/_doc/2?timeout=1m", None).await;
    t.send(
        "PUT",
        "/{index}/_doc/3?timeout=soon",
        Some(r#"{"title":"c"}"#),
    )
    .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn create_refuses_an_existing_id() {
    let mut t = Transcript::create("docs-create", &strict_index()).await;
    t.send("PUT", "/{index}/_create/1", Some(r#"{"title":"a"}"#))
        .await;
    t.send("PUT", "/{index}/_create/1", Some(r#"{"title":"b"}"#))
        .await;
    t.send("POST", "/{index}/_create/2", Some(r#"{"title":"c"}"#))
        .await;
    t.send("DELETE", "/{index}/_doc/2", None).await;
    t.send("PUT", "/{index}/_create/2", Some(r#"{"title":"d"}"#))
        .await;
    t.send("GET", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn post_without_an_id_generates_one() {
    let mut t = Transcript::create("docs-generated", &strict_index()).await;
    let first = t
        .send("POST", "/{index}/_doc", Some(r#"{"title":"a"}"#))
        .await;
    let second = t
        .send("POST", "/{index}/_doc", Some(r#"{"title":"b"}"#))
        .await;
    let ids = [&first, &second].map(|body| body["_id"].as_str().unwrap().to_owned());
    assert_ne!(ids[0], ids[1]);
    for id in &ids {
        assert_eq!(id.len(), 20, "{id}");
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{id}"
        );
    }
    let got = t
        .send("GET", &format!("/{{index}}/_doc/{}", ids[0]), None)
        .await;
    assert_eq!(got["_source"], json!({"title": "a"}));
    assert_json_snapshot!(t.finish().await, {
        "[]._id" => "[id]",
        "[].body._id" => "[id]",
        "[].location" => "[location]",
        "[].request" => "[request]",
    });
}

#[tokio::test]
async fn ids_may_hold_any_character_up_to_512_bytes() {
    let mut t = Transcript::create("docs-ids", &strict_index()).await;
    let longest = "x".repeat(512);
    let too_long = "x".repeat(513);
    t.send("PUT", "/{index}/_doc/a%2Fb%20c", Some(r#"{"title":"a"}"#))
        .await;
    t.send("GET", "/{index}/_doc/a%2Fb%20c", None).await;
    t.send("PUT", "/{index}/_doc/_underscore", Some(r#"{"title":"b"}"#))
        .await;
    let body = t
        .send(
            "PUT",
            &format!("/{{index}}/_doc/{longest}"),
            Some(r#"{"title":"c"}"#),
        )
        .await;
    assert_eq!(body["result"], "created");
    t.send(
        "PUT",
        &format!("/{{index}}/_doc/{too_long}"),
        Some(r#"{"title":"d"}"#),
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn shards_count_the_configured_replicas() {
    let body =
        json!({"mappings": {"dynamic": "strict", "properties": {"title": {"type": "keyword"}}}});
    let mut t = Transcript::create("docs-replicas", &body).await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":"a"}"#))
        .await;
    t.send("DELETE", "/{index}/_doc/1", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn document_routes_on_a_missing_index_return_404() {
    let response = get("/docs-missing-index/_doc/1").await;
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap();
    let response = json!({"status": status, "body": body});
    assert_json_snapshot!(response);
    let head = reqwest::Client::new()
        .head(format!(
            "{}/docs-missing-index/_doc/1",
            edgewit_e2e::base_url()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(head.status().as_u16(), 404);
}
