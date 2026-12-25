//! `search.allow_expensive_queries: false`, set through `PUT /_cluster/settings`, refuses queries that read every word of
//! a field. The setting is the node's, so this file runs alone in its own process. What OpenSearch 3.10.1 answers is
//! recorded from it.

mod common;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

const REASON: &str =
    "[wildcard] queries cannot be executed when 'search.allow_expensive_queries' is set to false.";

#[tokio::test]
async fn the_cluster_setting_refuses_expensive_queries() {
    let server = server();
    server
        .put("/logs/_doc/1?refresh=true")
        .json(&json!({"host": "web-1", "text": "one two three"}))
        .await
        .assert_status_success();
    let set = async |value: Value| {
        server
            .put("/_cluster/settings")
            .json(&json!({"transient": {"search.allow_expensive_queries": value}}))
            .await
    };
    let search = async |query: Value| {
        let answer = server.post("/logs/_search").json(&json!({"query": query}));
        answer.await
    };
    let wildcard = json!({"wildcard": {"host.keyword": "web-*"}});

    set(json!(false)).await.assert_status_ok();
    let refused = search(wildcard.clone()).await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    let error = refused.json::<Value>();
    let cause = &error["error"]["failed_shards"][0]["reason"];
    assert_eq!(cause["type"], "query_shard_exception", "{error}");
    assert_eq!(
        cause["caused_by"],
        json!({"type": "exception", "reason": REASON})
    );
    // A lenient part finds nothing, and the words are found.
    for (query, hits) in [("text:t*", 0), ("text:t* OR text:one", 1)] {
        let found = search(json!({"query_string": {"query": query}})).await;
        found.assert_status_ok();
        assert_eq!(
            found.json::<Value>()["hits"]["total"]["value"],
            hits,
            "{query}"
        );
    }

    let bad = set(json!("no")).await;
    bad.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        bad.json::<Value>()["error"]["reason"],
        "Failed to parse value [no] as only [true] or [false] are allowed."
    );

    set(Value::Null).await.assert_status_ok();
    let found = search(wildcard).await.json::<Value>();
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}
