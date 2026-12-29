//! What the cluster settings of alerting, index policies, rollups and notifications do (ADR 0448). OpenSearch 3.10.1 gave
//! the expected answers, but where a test says otherwise. The settings hold for the whole process, so these files run
//! alone in their own, one test at a time.

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    http::{Method, StatusCode},
};
use axum_test::TestServer;
use edgewit::{
    alerting::run, config::notifications::Notifications, forward::run::Source, node::Node,
    notifications::Notifier,
};
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::MutexGuard;

mod alert_histories;
mod alerts;
mod clusters;
mod history;
mod messages;
mod policies;
mod ppl_monitors;
mod request_cache;
mod rollups;
#[path = "../common/slow.rs"]
mod slow;

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 2023-11-14T22:13:20Z.
const NOW: i64 = 1_700_000_000_000;

struct App {
    server: TestServer,
    engine: Arc<Engine>,
    node: Arc<Node>,
    api: Router,
    /// The messages that came to `url`.
    heard: Arc<Mutex<Vec<String>>>,
    url: String,
    data: TempDir,
    _turn: MutexGuard<'static, ()>,
}

/// A node of its own with `settings`.
async fn alone(settings: Value) -> App {
    let turn = TURN.lock().await;
    let data = tempfile::tempdir().expect("a directory");
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
    engine.recover().expect("an empty directory");
    let notifier = Notifier::new(&Notifications::default()).expect("a notifier");
    let node = Arc::new(Node {
        data_dir: data.path().to_owned(),
        notifier: Arc::new(notifier),
        ..Node::default()
    });
    let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
    let source = Source {
        engine: Arc::clone(&engine),
        node: Arc::clone(&node),
        cluster: None,
    };
    run::start(source, api.clone());
    let heard = Arc::default();
    let app = App {
        server: TestServer::new(api.clone()),
        engine,
        node,
        api,
        url: listen(Arc::clone(&heard)).await,
        heard,
        data,
        _turn: turn,
    };
    // Any change puts the defaults of the others in effect, in place of what the test before this one left.
    app.set(json!({"plugins.rollup.enabled": true})).await;
    if settings != json!({}) {
        app.set(settings).await;
    }
    app
}

/// Starts a web server that keeps what it hears, and answers its URL.
async fn listen(heard: Arc<Mutex<Vec<String>>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let sink = Router::new().fallback(move |body: String| async move {
        if body.contains("slowly") {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
        heard.lock().expect("lock").push(body);
    });
    tokio::spawn(async move { axum::serve(listener, sink).await });
    url
}

impl App {
    async fn call(&self, request: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let mut request = self.server.method(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let answer = request.await;
        let text = answer.text();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (answer.status_code(), body)
    }

    async fn ok(&self, request: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(request, body).await;
        assert!(status.is_success(), "{request}: {status} {answer}");
        answer
    }

    /// Why alerting refuses `request`.
    async fn refused(&self, request: &str, body: Value) -> String {
        let (status, answer) = self.call(request, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(answer["error"]["type"], "alerting_exception", "{answer}");
        let reason = answer["error"]["reason"].as_str().expect("a reason");
        reason.to_owned()
    }

    async fn set(&self, settings: Value) {
        let body = json!({"transient": settings});
        self.ok("PUT /_cluster/settings", Some(body)).await;
    }

    /// Makes a channel to `url` of the test.
    async fn channel(&self, id: &str) {
        let channel = json!({"config_id": id, "config": {
            "name": id, "config_type": "webhook", "webhook": {"url": self.url},
        }});
        self.ok("POST /_plugins/_notifications/configs", Some(channel))
            .await;
    }

    fn heard(&self) -> usize {
        self.heard.lock().expect("lock").len()
    }
}
