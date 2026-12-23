use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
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

/// A read-only cluster still records who tries what (ADR 0133).
#[rstest]
#[case::by_default(false)]
#[case::while_read_only(true)]
#[tokio::test]
async fn internal_opensearch_writes_events_into_the_days_index(#[case] read_only: bool) {
    let data_dir = tempfile::tempdir().expect("data dir");
    let catalog = Arc::new(Catalog::open(data_dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, data_dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let api = crate::app(engine);
    let block = format!(r#"{{"persistent":{{"cluster.blocks.read_only":{read_only}}}}}"#);
    let request = Request::put("/_cluster/settings")
        .body(Body::from(block))
        .expect("request");
    let response = api.clone().oneshot(request).await.expect("answer");
    assert!(response.status().is_success());
    let send = spawn(Target::Index {
        pattern: "'security-auditlog-'YYYY.MM.dd".to_owned(),
        api: api.clone(),
    });
    let mut event = Event::new(
        Category::FailedLogin,
        Some(Origin::Rest),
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

/// A cluster that has just started has no manager yet, or has not recovered its state.
#[rstest]
#[case::until_the_cluster_is_ready(60, true)]
#[case::but_not_forever(61, false)]
#[tokio::test(start_paused = true)]
async fn internal_opensearch_waits_for_a_cluster_that_answers_503(
    #[case] unavailable: usize,
    #[case] written: bool,
) {
    let (sent, mut bulks) = tokio::sync::mpsc::unbounded_channel();
    let requests = Arc::new(AtomicUsize::new(0));
    let api = axum::Router::new().fallback(move |request: Request<Body>| {
        let (sent, requests) = (sent.clone(), Arc::clone(&requests));
        async move {
            if requests.fetch_add(1, Ordering::Relaxed) < unavailable {
                return (StatusCode::SERVICE_UNAVAILABLE, "{}");
            }
            if request.uri().path() == "/_bulk" {
                let body = to_bytes(request.into_body(), usize::MAX).await;
                let _ = sent.send(body.unwrap_or_default());
            }
            (StatusCode::OK, "{}")
        }
    });
    let send = spawn(Target::Index {
        pattern: "'audit'".to_owned(),
        api,
    });

    let event = failed_login("mallory");
    let millis = MILLIS;
    send.send(Record { millis, event }).await.expect("queued");
    drop(send);

    let bulk = bulks.recv().await;
    assert_eq!(
        bulk.is_some_and(|body| String::from_utf8_lossy(&body).contains("mallory")),
        written
    );
}

/// A request a test server received.
#[derive(Debug, Clone)]
pub(super) struct Received {
    pub method: String,
    pub uri: String,
    pub content_type: String,
    pub authorization: String,
    pub body: String,
}

/// A server on a free local port that answers every request with `status` and `answer`, and the requests it got.
pub(super) async fn capture(
    status: u16,
    answer: &'static str,
) -> (String, tokio::sync::mpsc::UnboundedReceiver<Received>) {
    let (send, receive) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().fallback(move |request: Request<Body>| {
        let send = send.clone();
        async move {
            let received = {
                let header = |name: axum::http::header::HeaderName| {
                    request
                        .headers()
                        .get(name)
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_owned()
                };
                Received {
                    method: request.method().to_string(),
                    uri: request.uri().to_string(),
                    content_type: header(axum::http::header::CONTENT_TYPE),
                    authorization: header(axum::http::header::AUTHORIZATION),
                    body: String::new(),
                }
            };
            let body = to_bytes(request.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            let _ = send.send(Received {
                body: String::from_utf8_lossy(&body).into_owned(),
                ..received
            });
            (
                axum::http::StatusCode::from_u16(status).expect("status"),
                answer,
            )
        }
    });
    let addr = serve(app).await;
    (addr, receive)
}

/// Serves `app` on a free local port and returns its `host:port`.
pub(super) async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr").to_string();
    tokio::spawn(async move { axum::serve(listener, app).await });
    addr
}

/// A failed login of `user` by the node `node-1`.
pub(super) fn failed_login(user: &str) -> Event {
    let node = Node {
        name: "node-1".into(),
        ..Node::default()
    };
    let mut event = Event::new(
        Category::FailedLogin,
        Some(Origin::Rest),
        Some(Origin::Rest),
        &node,
        "2026-12-21T06:10:12.123+00:00".into(),
    );
    event.set("audit_request_effective_user", user);
    event
}
