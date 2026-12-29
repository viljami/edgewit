//! The circuit breakers (ADR 0457) of a whole server. Their limits are the process's, so the tests take turns.

use std::sync::Arc;

use axum::body::Body;
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use futures_util::stream;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Mutex;

static TURN: Mutex<()> = Mutex::const_new(());

fn server() -> (TestServer, TempDir) {
    let dir = tempfile::tempdir().expect("data dir");
    let catalog = Arc::new(Catalog::open(dir.path()).expect("catalog"));
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().expect("nothing to recover");
    let app = edgewit::app(Arc::new(engine));
    let app = edgewit::limits::in_flight::layer(app);
    (TestServer::new(app), dir)
}

async fn set(server: &TestServer, settings: Value) {
    let body = json!({"transient": settings});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

async fn breakers(server: &TestServer) -> Value {
    let stats: Value = server.get("/_nodes/stats/breaker").await.json();
    let nodes = stats["nodes"].as_object().expect("nodes");
    nodes.values().next().expect("a node")["breakers"].clone()
}

/// `{"query": {"match_all": {}}}` with spaces up to `length` bytes.
fn search(length: usize) -> String {
    let query = r#"{"query":{"match_all":{}}"#;
    format!("{query}{}}}", " ".repeat(length - query.len() - 1))
}

#[tokio::test]
async fn a_body_past_the_limit_is_refused() {
    let _turn = TURN.lock().await;
    let (server, _dir) = server();
    let limit = "network.breaker.inflight_requests.limit";
    set(&server, json!({limit: "4kb"})).await;
    let before = breakers(&server).await["in_flight_requests"]["tripped"].as_u64();

    let post = || server.post("/_search").content_type("application/json");
    let answer = post().text(search(2048)).await;
    assert_eq!(answer.status_code(), 200, "{}", answer.text());
    let refused = post().text(search(2126)).await;
    assert_eq!(refused.status_code(), 429);
    let reason = "[in_flight_requests] Data too large, data for [<http_request>] would be [4252/4.1kb], which is larger \
                  than the limit of [4096/4kb]";
    let cause = json!({"type": "circuit_breaking_exception", "reason": reason,
        "bytes_wanted": 4252, "bytes_limit": 4096, "durability": "TRANSIENT"});
    let mut expected = json!({"error": cause, "status": 429});
    expected["error"]["root_cause"] = json!([cause]);
    assert_eq!(refused.json::<Value>(), expected);

    let chunks = |count: usize| {
        let text = search(count * 100).into_bytes();
        let chunks: Vec<_> = text.chunks(100).map(<[u8]>::to_vec).collect();
        Body::from_stream(stream::iter(
            chunks.into_iter().map(Ok::<_, std::io::Error>),
        ))
    };
    let chunked = |count: usize| {
        let request =
            axum::http::Request::post("/_search").header("content-type", "application/json");
        let request = request.body(chunks(count)).expect("a request");
        tower::ServiceExt::oneshot(
            edgewit::limits::in_flight::layer(
                axum::Router::new().fallback(async |body: String| body.len().to_string()),
            ),
            request,
        )
    };
    assert_eq!(chunked(20).await.expect("an answer").status(), 200);
    assert_eq!(chunked(21).await.expect("an answer").status(), 429);

    let now = breakers(&server).await;
    let shown = &now["in_flight_requests"];
    assert_eq!(shown["tripped"].as_u64(), before.map(|before| before + 2));
    assert_eq!(shown["limit_size"], "4kb");
    assert_eq!(shown["overhead"], 2.0);
    // The request that asks has no body.
    assert_eq!(shown["estimated_size_in_bytes"], 0);
    set(&server, json!({limit: null})).await;
}

#[tokio::test]
async fn an_administrator_can_undo_a_limit_of_0() {
    let _turn = TURN.lock().await;
    let (server, _dir) = server();
    let limit = "network.breaker.inflight_requests.limit";
    set(&server, json!({limit: "0b"})).await;
    assert_eq!(server.get("/_cat/indices").await.status_code(), 429);
    server.get("/_cluster/health").await.assert_status_ok();
    set(&server, json!({limit: "-1"})).await;
    server.get("/_cat/indices").await.assert_status_ok();
    let shown = breakers(&server).await["in_flight_requests"].take();
    assert_eq!(
        (&shown["limit_size_in_bytes"], &shown["limit_size"]),
        (&json!(-1), &json!("-1b"))
    );
    set(&server, json!({limit: null})).await;
}

#[tokio::test]
async fn every_breaker_has_its_settings() {
    let _turn = TURN.lock().await;
    let (server, _dir) = server();
    set(&server, json!({"indices.breaker": {
        "request": {"limit": "1kb", "overhead": 3}, "fielddata": {"limit": "2kb", "overhead": 4}, "total.limit": "3kb",
    }}))
    .await;
    let shown = breakers(&server).await;
    let of = |name: &str| {
        (
            shown[name]["limit_size"].clone(),
            shown[name]["overhead"].clone(),
        )
    };
    assert_eq!(of("request"), (json!("1kb"), json!(3.0)));
    assert_eq!(of("fielddata"), (json!("2kb"), json!(4.0)));
    assert_eq!(of("parent"), (json!("3kb"), json!(1.0)));

    let body = " ".repeat(1600);
    let refused = server.post("/_analyze").text(body).await;
    let reason = refused.json::<Value>()["error"]["reason"].to_string();
    assert!(reason.contains("[parent] Data too large"), "{reason}");
    set(&server, json!({"indices.breaker.*": null})).await;
}
