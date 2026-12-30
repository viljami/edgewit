//! Scripts in ingest pipelines (ADR 0487) where Edgewit answers otherwise than OpenSearch, or where its own code comes in.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// A node with the pipeline `p` of `processors`.
async fn node(processors: Value) -> AppServer {
    let server = server();
    let body = json!({"processors": processors});
    let made = server.put("/_ingest/pipeline/p").json(&body).await;
    made.assert_status_ok();
    server
}

async fn source(server: &AppServer, id: &str) -> Value {
    let path = format!("/docs/_doc/{id}");
    server.get(&path).await.json::<Value>()["_source"].clone()
}

#[rstest]
#[case("_version")]
#[case("_version_type")]
#[case("_if_seq_no")]
#[case("_if_primary_term")]
#[tokio::test]
async fn a_pipeline_cannot_set_a_version(#[case] name: &str) {
    let server = node(json!([{"script": format!("ctx.{name} = 5")}])).await;
    let body = json!({"n": 1});
    let refused = server.put("/docs/_doc/1?pipeline=p").json(&body).await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    let why = format!("an ingest pipeline of Edgewit cannot set [{name}]");
    assert_eq!(refused.json::<Value>()["error"]["reason"], why);

    let body = json!({"docs": [{"_source": {}}]});
    let shown = server
        .post("/_ingest/pipeline/p/_simulate")
        .json(&body)
        .await;
    assert_eq!(shown.json::<Value>()["docs"][0]["doc"][name], "5");
}

#[tokio::test]
async fn an_update_runs_the_scripts_of_its_pipeline() {
    let server = node(json!([
        {"script": {"source": "ctx.sum = ctx.a + ctx.b", "if": "ctx.b != null"}}
    ]))
    .await;
    let settings = json!({"settings": {"index.default_pipeline": "p"}});
    server.put("/docs").json(&settings).await.assert_status_ok();
    let written = server.put("/docs/_doc/1").json(&json!({"a": 1})).await;
    written.assert_status(StatusCode::CREATED);
    assert_eq!(source(&server, "1").await, json!({"a": 1}));

    let body = json!({"script": "ctx._source.b = 4"});
    let updated = server.post("/docs/_update/1").json(&body).await;
    updated.assert_status_ok();
    assert_eq!(
        source(&server, "1").await,
        json!({"a": 1, "b": 4, "sum": 5})
    );
}

#[tokio::test]
async fn a_stored_script_may_change_or_go_away() {
    let server = server();
    let store = async |source: &str| {
        let body = json!({"script": {"lang": "painless", "source": source}});
        server
            .put("/_scripts/s")
            .json(&body)
            .await
            .assert_status_ok();
    };
    store("ctx.n = 1").await;
    let body = json!({"processors": [{"script": {"id": "s"}}]});
    server
        .put("/_ingest/pipeline/p")
        .json(&body)
        .await
        .assert_status_ok();
    store("ctx.n = 2").await;
    let write = async || server.put("/docs/_doc/1?pipeline=p").json(&json!({})).await;
    write().await.assert_status(StatusCode::CREATED);
    assert_eq!(source(&server, "1").await, json!({"n": 2}));

    server.delete("/_scripts/s").await.assert_status_ok();
    let refused = write().await;
    refused.assert_status(StatusCode::NOT_FOUND);
    let why = "unable to find script [s] in cluster state";
    assert_eq!(refused.json::<Value>()["error"]["reason"], why);
}

#[tokio::test]
async fn a_script_without_an_end_fails_its_document_only() {
    let server = node(json!([
        {"script": {"source": "def l = []; while (true) { l.add('0123456789') }", "if": "ctx.n == 2"}}
    ]))
    .await;
    let lines = "{\"index\":{\"_id\":\"1\"}}\n{\"n\":1}\n{\"index\":{\"_id\":\"2\"}}\n{\"n\":2}\n";
    let answer = server.post("/docs/_bulk?pipeline=p").text(lines).await;
    let items = answer.json::<Value>()["items"].clone();
    assert_eq!(items[0]["index"]["status"], 201);
    assert_eq!(items[1]["index"]["error"]["type"], "script_exception");
}

#[tokio::test]
async fn a_context_shows_what_its_scripts_have() {
    let server = server();
    let listed = server
        .get("/_scripts/painless/_context")
        .await
        .json::<Value>();
    let all = json!(["ingest", "painless_test", "processor_conditional", "update"]);
    assert_eq!(listed["contexts"], all);
    let has = async |context: &str| {
        let path = format!("/_scripts/painless/_context?context={context}");
        let shown = server.get(&path).await.json::<Value>();
        let classes = shown["classes"].as_array().unwrap().clone();
        classes
            .iter()
            .any(|class| class["name"] == "org.opensearch.ingest.common.Processors")
    };
    assert!(has("ingest").await);
    assert!(!has("processor_conditional").await);
}
