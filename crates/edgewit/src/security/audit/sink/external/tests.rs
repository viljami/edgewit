use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::External;
use crate::{
    config::audit::{Audit, AuditType, Secret},
    security::audit::sink::tests::{capture, failed_login, serve},
};

fn settings(endpoints: &[String]) -> Audit {
    Audit {
        kind: AuditType::ExternalOpensearch,
        http_endpoints: endpoints.to_vec(),
        ..Audit::default()
    }
}

#[tokio::test]
async fn events_go_to_the_first_node_that_takes_them() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let catalog = Arc::new(Catalog::open(data_dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, data_dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let api = crate::app(engine);
    let live = serve(api.clone()).await;
    // Nothing listens on port 1: the next node takes the events.
    let external =
        External::new(&settings(&["http://127.0.0.1:1".to_owned(), live])).expect("external");
    let events = [
        failed_login("mallory").into_value(),
        failed_login("eve").into_value(),
    ];
    external
        .write("security-auditlog-2026.12.21", &events)
        .await
        .expect("written");

    let request = Request::get("/security-auditlog-2026.12.21/_search")
        .body(Body::empty())
        .expect("request");
    let response = api.oneshot(request).await.expect("answer");
    let answer: Value = serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
    let mut users: Vec<&Value> = answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| &hit["_source"]["audit_request_effective_user"])
        .collect();
    users.sort_by_key(|user| user.as_str());
    assert_eq!(users, [&json!("eve"), &json!("mallory")]);
}

#[tokio::test]
async fn the_index_is_created_and_written_with_basic_authentication() {
    let (addr, mut received) = capture(200, r#"{"errors":false,"items":[]}"#).await;
    let mut audit = settings(&[addr]);
    audit.username = Some("auditor".to_owned());
    audit.password = Some(Secret("changeme".to_owned()));
    let external = External::new(&audit).expect("external");
    external
        .write("audit", &[json!({"audit_category": "FAILED_LOGIN"})])
        .await
        .expect("written");

    let create = received.recv().await.expect("the index creation");
    assert_eq!(
        (create.method.as_str(), create.uri.as_str()),
        ("PUT", "/audit")
    );
    assert_eq!(
        create.body,
        r#"{"settings":{"index.number_of_shards":1,"index.auto_expand_replicas":"0-1"}}"#
    );
    let got = received.recv().await.expect("the bulk request");
    assert_eq!(
        (got.method.as_str(), got.uri.as_str()),
        ("POST", "/_bulk?refresh=true")
    );
    assert_eq!(got.content_type, "application/x-ndjson");
    assert_eq!(got.authorization, "Basic YXVkaXRvcjpjaGFuZ2VtZQ==");
    assert_eq!(
        got.body,
        "{\"index\":{\"_index\":\"audit\"}}\n{\"audit_category\":\"FAILED_LOGIN\"}\n"
    );
}

#[tokio::test]
async fn a_refused_item_fails_the_write() {
    let answer = r#"{"errors":true,"items":[{"index":{"error":{"reason":"index is read-only"}}}]}"#;
    let (addr, _received) = capture(200, answer).await;
    let external = External::new(&settings(&[addr])).expect("external");
    let err = external.write("audit", &[json!({})]).await.unwrap_err();
    assert_eq!(err, "index is read-only");
}

#[tokio::test]
async fn no_node_taking_the_events_fails_with_the_last_error() {
    let (addr, _received) = capture(503, "{}").await;
    let external =
        External::new(&settings(&["127.0.0.1:1".to_owned(), addr.clone()])).expect("external");
    let err = external.write("audit", &[json!({})]).await.unwrap_err();
    assert_eq!(err, format!("{addr} answered 503 Service Unavailable"));
}
