//! Edgewit-only `_bulk` behavior (spec §5, ADR 0007): a missing index is a per-item 404 and is never created, a
//! bulk far larger than one batch is written whole, and a request that fails after its first batch keeps the
//! batches written before the failure.

use std::fmt::Write;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, put_index, unique_name};
use edgewit_e2e::base_url;

/// Edgewit writes a batch once it holds this many operations (ADR 0007).
const BATCH_OPERATIONS: usize = 1000;

async fn send(method: Method, path: &str, body: Option<String>) -> (StatusCode, Value) {
    let mut request = reqwest::Client::new().request(method, format!("{}{path}", base_url()));
    if let Some(body) = body {
        request = request
            .header("content-type", "application/x-ndjson")
            .body(body);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn create(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {"k": {"type": "keyword"}, "n": {"type": "long"}, "at": {"type": "date"}, "pad": {"type": "keyword"}}}
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

/// `count` index operations with ids `0..count`, each with a source of about 120 bytes.
fn documents(count: usize) -> String {
    let mut body = String::new();
    for n in 0..count {
        let source = json!({"k": format!("key-{}", n % 97), "n": n, "at": "2026-01-01T00:00:00Z", "pad": "x".repeat(40)});
        writeln!(
            body,
            "{}\n{source}",
            json!({"index": {"_id": n.to_string()}})
        )
        .unwrap();
    }
    body
}

#[tokio::test]
async fn a_missing_index_is_a_per_item_404_and_is_never_created() {
    let name = create("bulk-missing").await;
    let missing = unique_name("bulk-never-created");
    let body = format!(
        "{}\n{{}}\n{}\n{{}}\n",
        json!({"index": {"_index": missing, "_id": "1"}}),
        json!({"index": {"_index": name, "_id": "1"}})
    );
    let (status, answer) = send(Method::POST, "/_bulk", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["errors"], true);
    let item = &answer["items"][0]["index"];
    assert_eq!(item["status"], 404, "{answer}");
    assert_eq!(
        item["error"],
        json!({
            "type": "index_not_found_exception",
            "reason": format!("no such index [{missing}]"),
            "index": missing,
            "index_uuid": "_na_",
            "resource.type": "index_expression",
            "resource.id": missing,
        })
    );
    assert_eq!(answer["items"][1]["index"]["status"], 201, "{answer}");
    let (status, _) = send(Method::HEAD, &format!("/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the index was created");
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_bulk_of_many_batches_is_written_whole() {
    let name = create("bulk-large").await;
    let count = 60 * BATCH_OPERATIONS;
    let (status, answer) = send(
        Method::POST,
        &format!("/{name}/_bulk"),
        Some(documents(count)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["errors"], false);
    let items = answer["items"].as_array().unwrap();
    assert_eq!(items.len(), count);
    for (n, item) in items.iter().enumerate() {
        assert_eq!(item["index"]["_id"], n.to_string());
        assert_eq!(item["index"]["_seq_no"], n);
    }
    for n in [0, count / 2, count - 1] {
        let (status, doc) = send(Method::GET, &format!("/{name}/_doc/{n}"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(doc["_source"]["n"], n);
    }
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_request_that_fails_late_keeps_its_earlier_batches() {
    let name = create("bulk-late-failure").await;
    let mut body = documents(2 * BATCH_OPERATIONS);
    body.push_str("[\"not an action\"]\n");
    let (status, answer) = send(Method::POST, &format!("/{name}/_bulk"), Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
    let (status, _) = send(Method::GET, &format!("/{name}/_doc/0"), None).await;
    assert_eq!(status, StatusCode::OK, "the first batch was written");
    delete_index_quietly(&name).await;
}
