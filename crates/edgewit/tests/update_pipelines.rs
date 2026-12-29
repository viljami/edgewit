//! Updates through ingest pipelines (ADR 0472) where OpenSearch's answers cannot be compared: it fails on a dropped
//! document with an internal error, has no `split`, and answers a moved one with the version conflict of another index.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

fn document() -> Value {
    json!({"n": 0, "list": [{"x": 1}, {"x": 2}]})
}

/// A node whose index `docs`, with document `1`, has `processor` in its default pipeline.
async fn node(processor: Value) -> AppServer {
    let server = server();
    let body = json!({"processors": [processor]});
    let made = server.put("/_ingest/pipeline/p").json(&body).await;
    made.assert_status_ok();
    let written = server.put("/docs/_doc/1").json(&document()).await;
    written.assert_status_success();
    let settings = json!({"index.default_pipeline": "p"});
    let set = server.put("/docs/_settings").json(&settings).await;
    set.assert_status_ok();
    server.post("/docs/_refresh").await.assert_status_ok();
    server
}

async fn source(server: &AppServer) -> Value {
    server.get("/docs/_doc/1").await.json::<Value>()["_source"].clone()
}

#[tokio::test]
async fn an_update_whose_document_is_dropped_writes_nothing() {
    let server = node(json!({"drop": {}})).await;

    let body = json!({"doc": {"n": 1}});
    let answer = server.post("/docs/_update/1").json(&body).await;

    answer.assert_status_ok();
    answer.assert_json(&json!({
        "_index": "docs", "_id": "1", "_version": -3, "result": "noop",
        "_shards": {"total": 0, "successful": 0, "failed": 0},
    }));
    assert_eq!(source(&server).await, document());
}

const MOVED: &str =
    "an ingest pipeline cannot change [_index] or [_id] of a document that is updated";

#[rstest]
#[case::to_another_index(json!({"set": {"field": "_index", "value": "other"}}), MOVED)]
#[case::to_another_id(json!({"set": {"field": "_id", "value": "2"}}), MOVED)]
#[case::into_parts(
    json!({"split_document": {"field": "list"}}), "an ingest pipeline cannot split a document that is updated"
)]
#[tokio::test]
async fn an_updated_document_stays_one_where_it_is(
    #[case] processor: Value,
    #[case] why: &str,
    #[values("_update/1", "_update_by_query")] path: &str,
) {
    let server = node(processor).await;

    let body = if path == "_update/1" {
        json!({"doc": {"n": 1}})
    } else {
        json!({})
    };
    let answer = server.post(&format!("/docs/{path}")).json(&body).await;

    answer.assert_status(StatusCode::BAD_REQUEST);
    let answer = answer.json::<Value>();
    let error = answer
        .get("error")
        .unwrap_or_else(|| &answer["failures"][0]["cause"]);
    assert_eq!(error["reason"], why, "{answer}");
    assert_eq!(source(&server).await, document());
}

/// The pipelines run without the shard's lock, so other updates come between: none is lost.
#[tokio::test(flavor = "multi_thread")]
async fn updates_at_the_same_time_all_count() {
    let server = node(json!({"set": {"field": "seen", "value": true}})).await;

    let updates = (0..20).map(|n| {
        let mut doc = serde_json::Map::new();
        doc.insert(format!("f{n}"), n.into());
        let body = json!({"doc": doc});
        let server = &server;
        async move { server.post("/docs/_update/1").json(&body).await }
    });
    for answer in futures_util::future::join_all(updates).await {
        answer.assert_status_ok();
    }

    let source = source(&server).await;
    for n in 0..20 {
        assert_eq!(source[format!("f{n}")], n, "{source}");
    }
    assert_eq!(source["seen"], true);
}

/// A pipeline adds a field that is not mapped yet, and leaves out one that the mapping refuses.
#[rstest]
#[case::update("_update/1", json!({"doc": {"n": "none"}}))]
#[case::by_query("_update_by_query", json!({}))]
#[tokio::test]
async fn what_the_pipelines_leave_is_what_is_mapped_and_checked(
    #[case] path: &str,
    #[case] body: Value,
) {
    let script = json!({"rename": {"field": "n", "target_field": "word"}});
    let server = node(script).await;

    let answer = server.post(&format!("/docs/{path}")).json(&body).await;

    answer.assert_status_ok();
    let word = body.pointer("/doc/n").cloned().unwrap_or(json!(0));
    assert_eq!(
        source(&server).await,
        json!({"word": word, "list": document()["list"]})
    );
    let mapping = server.get("/docs/_mapping").await.json::<Value>();
    let field = &mapping["docs"]["mappings"]["properties"]["word"]["type"];
    assert_eq!(field, if word == 0 { "long" } else { "text" });
}
