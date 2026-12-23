//! Documents that ingest pipelines move to other indices.

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{as_user, fixture, indices};

/// As in OpenSearch, which checks the documents of a write again once its pipelines have run.
#[tokio::test]
async fn a_pipeline_moves_a_document_only_where_its_user_may_write() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (admin, writer) = (as_user("admin"), as_user("writer"));
    fixture
        .server
        .put("/_ingest/pipeline/move")
        .add_header(admin.0.clone(), admin.1.clone())
        .json(&json!({"processors": [{"set": {"field": "_index", "value": "{{to}}"}}]}))
        .await
        .assert_status_ok();
    let index = |to: &str| {
        fixture
            .server
            .put("/logs-a/_doc/1?pipeline=move")
            .add_header(writer.0.clone(), writer.1.clone())
            .json(&json!({ "to": to }))
    };
    index("logs-b").await.assert_status(StatusCode::CREATED);
    let refused = index("secret").await;
    refused.assert_status(StatusCode::FORBIDDEN);
    let refused: Value = refused.json();
    assert_eq!(refused["error"]["type"], "security_exception");
    let reason = refused["error"]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("no permissions for [indices:data/write/bulk[s]] and User [name=writer"),
        "{reason}"
    );
    // It may not create the index either.
    let refused: Value = index("other").await.json();
    let reason = refused["error"]["reason"].as_str().unwrap();
    assert!(reason.contains("indices:admin/create"), "{reason}");

    let body = concat!(
        "{\"index\":{\"_index\":\"logs-a\",\"pipeline\":\"move\"}}\n{\"to\":\"secret\"}\n",
        "{\"index\":{\"_index\":\"logs-a\",\"pipeline\":\"move\"}}\n{\"to\":\"logs-b\"}\n",
    );
    let answer: Value = fixture
        .server
        .post("/_bulk")
        .add_header(writer.0.clone(), writer.1.clone())
        .content_type("application/x-ndjson")
        .text(body)
        .await
        .json();
    assert_eq!(answer["items"][0]["index"]["status"], 403, "{answer}");
    assert_eq!(answer["items"][1]["index"]["status"], 201, "{answer}");
}

#[tokio::test]
async fn a_reindex_moves_documents_only_where_its_user_may_write() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("admin");
    for (path, body) in [
        ("/logs-a/_doc/1?refresh=true", json!({"msg": "a"})),
        (
            "/_ingest/pipeline/move",
            json!({"processors": [{"set": {"field": "_index", "value": "secret"}}]}),
        ),
    ] {
        let sent = fixture.server.put(path).json(&body);
        sent.add_header(name.clone(), value.clone())
            .await
            .assert_status_success();
    }
    let (name, value) = as_user("writer");
    let answer: Value = fixture
        .server
        .post("/_reindex")
        .add_header(name, value)
        .json(&json!({"source": {"index": "logs-a"}, "dest": {"index": "logs-b", "pipeline": "move"}}))
        .await
        .json();
    assert_eq!(answer["created"], 0, "{answer}");
    assert_eq!(answer["failures"][0]["status"], 403, "{answer}");
}
