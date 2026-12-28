//! The log of a node whose levels change while it runs, and its lines about requests (ADR 0455). One test, because the log
//! is the process's.

use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};

/// What has been logged.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// The lines about requests since the last time, from their first bracket on, without the number and the time.
    fn requests(&self) -> Vec<String> {
        let bytes = std::mem::take(&mut *self.0.lock().expect("the log"));
        let text = String::from_utf8(bytes).expect("text");
        let lines = text.lines().filter(|line| line.contains("TRACE"));
        let lines = lines.map(|line| {
            let line = line.split_once("requests: [").expect("a request").1;
            let line = line.split_once(']').expect("its number").1;
            line.split(" after [").next().unwrap_or(line).to_owned()
        });
        lines.collect()
    }
}

async fn set(server: &TestServer, settings: Value) {
    let body = json!({"persistent": settings});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

#[tokio::test]
async fn requests_are_logged_when_asked_for() {
    let log = Log::default();
    let writer = log.clone();
    edgewit::logging::init_to(edgewit::config::Level::Warn, move || writer.clone());
    let dir = tempfile::tempdir().expect("data dir");
    let catalog = Arc::new(Catalog::open(dir.path()).expect("catalog"));
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    let app = edgewit::app(Arc::new(engine));
    let server = TestServer::new(edgewit::logging::requests::layer(app));
    let search = async || {
        let named = server.get("/none/_search?q=x");
        let named = named.add_header("X-Opaque-Id", "me");
        named.add_header("X-Request-Id", "7").await;
        server.get("/_cat/health").await;
    };

    search().await;
    assert_eq!(log.requests(), [""; 0]);

    let level = "logger.org.opensearch.http.HttpTracer";
    set(
        &server,
        json!({level: "TRACE", "http.tracer.exclude": "/_cluster/*"}),
    )
    .await;
    log.requests();
    search().await;
    let received = "[me][7][GET][/none/_search?q=x] received request from [unknown]";
    let sent = "[me][7][NOT_FOUND][404][application/json; charset=UTF-8][";
    let lines = log.requests();
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(lines[0], received);
    assert!(lines[1].starts_with(sent), "{lines:?}");
    assert!(
        lines[1].ends_with("] sent response to [unknown]"),
        "{lines:?}"
    );
    assert_eq!(
        lines[2],
        "[null][GET][/_cat/health] received request from [unknown]"
    );

    set(&server, json!({"http.tracer.include": ["*_search*"]})).await;
    search().await;
    assert_eq!(log.requests().len(), 2);

    set(&server, json!({level: "debug"})).await;
    search().await;
    assert_eq!(log.requests(), [""; 0]);

    set(&server, json!({level: null, "logger._root": "trace"})).await;
    search().await;
    assert!(log.requests().iter().any(|line| line == received));
}
