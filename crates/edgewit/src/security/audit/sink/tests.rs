use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_security::audit::{Category, Event, Node, Origin};
use rstest::rstest;
use serde_json::Value;
use tower::ServiceExt as _;

use super::{Record, Target, index_name, spawn};

/// 2026-12-21T06:10:12.123Z.
const MILLIS: i64 = 1_797_833_412_123;

#[rstest]
#[case::default_daily("'security-auditlog-'YYYY.MM.dd", "security-auditlog-2026.12.21")]
#[case::monthly("'auditlog-'yyyy.MM", "auditlog-2026.12")]
#[case::quoted_y_is_kept("'YY-audit-'YYYY", "YY-audit-2026")]
#[case::plain_name("'myauditlog'", "myauditlog")]
fn index_names_follow_the_date_pattern(#[case] pattern: &str, #[case] expected: &str) {
    assert_eq!(index_name(pattern, MILLIS), expected);
}

#[tokio::test]
async fn internal_opensearch_writes_events_into_the_days_index() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let catalog = Arc::new(Catalog::open(data_dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, data_dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let api = crate::app(engine);
    let send = spawn(Target::Index {
        pattern: "'security-auditlog-'YYYY.MM.dd".to_owned(),
        api: api.clone(),
    });
    let mut event = Event::new(
        Category::FailedLogin,
        Origin::Rest,
        Some(Origin::Rest),
        &Node::default(),
        "t".into(),
    );
    event.set("audit_request_effective_user", "mallory");
    send.send(Record {
        millis: MILLIS,
        event,
    })
    .await
    .expect("queued");

    let mut hits = Value::Null;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let request = Request::get("/security-auditlog-2026.12.21/_search?q=*")
            .body(Body::empty())
            .expect("request");
        let refresh = Request::post("/security-auditlog-2026.12.21/_refresh")
            .body(Body::empty())
            .expect("request");
        let _ = api.clone().oneshot(refresh).await;
        let response = api.clone().oneshot(request).await.expect("answer");
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        hits = serde_json::from_slice::<Value>(&bytes).expect("json")["hits"]["hits"].clone();
        if hits.as_array().is_some_and(|hits| !hits.is_empty()) {
            break;
        }
    }
    assert_eq!(hits[0]["_source"]["audit_category"], "FAILED_LOGIN");
    assert_eq!(
        hits[0]["_source"]["audit_request_effective_user"],
        "mallory"
    );
}
