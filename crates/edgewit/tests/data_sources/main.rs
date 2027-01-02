//! Data sources (ADR 0513), with the answers of OpenSearch 3.10.1, in front of a stand-in for a Prometheus server.

use std::sync::{Arc, Mutex};

use axum::{
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use axum_test::TestServer;
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

mod changes;
mod direct;
mod queries;

const SOURCES: &str = "/_plugins/_query/_datasources";

/// A request that the stand-in got.
#[derive(Debug, Clone)]
struct Heard {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
}

struct App {
    server: TestServer,
    heard: Arc<Mutex<Vec<Heard>>>,
    /// Where the stand-in is.
    url: String,
    data: TempDir,
}

impl App {
    /// A node that knows nothing yet, and a server for it to ask.
    async fn bare() -> Self {
        let data = tempfile::tempdir().expect("a directory");
        let catalog = Catalog::open(data.path()).expect("a catalog");
        let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
        engine.recover().expect("an empty directory");
        let node = Arc::new(Node {
            data_dir: data.path().to_owned(),
            ..Node::default()
        });
        let heard = Arc::default();
        Self {
            server: TestServer::new(edgewit::app_with(engine, node)),
            url: listen(Arc::clone(&heard)).await,
            heard,
            data,
        }
    }

    /// A node with the source `prom`.
    async fn start() -> Self {
        let app = Self::bare().await;
        let source = app.source("prom", &json!({}));
        app.ok(&format!("POST {SOURCES}"), Some(source)).await;
        app
    }

    /// The source `name` with `more` properties.
    fn source(&self, name: &str, more: &Value) -> Value {
        let mut properties = json!({"prometheus.uri": self.url});
        for (name, value) in more.as_object().into_iter().flatten() {
            properties[name] = value.clone();
        }
        json!({"name": name, "connector": "prometheus", "properties": properties})
    }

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

    /// What the plugin says is wrong: the status, the type and the details.
    async fn wrong(&self, request: &str, body: Option<Value>) -> (u16, String, String) {
        let (status, answer) = self.call(request, body).await;
        let text = |name: &str| {
            answer["error"][name]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        (status.as_u16(), text("type"), text("details"))
    }

    async fn set(&self, name: &str, value: Value) {
        let body = json!({"transient": {name: value}});
        self.ok("PUT /_cluster/settings", Some(body)).await;
    }

    /// What the stand-in heard since the last time: methods and decoded addresses.
    fn heard(&self) -> Vec<Heard> {
        std::mem::take(&mut *self.heard.lock().expect("lock"))
    }
}

async fn listen(heard: Arc<Mutex<Vec<Heard>>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    let answers = axum::Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: String| async move {
            let answer = answer(&method, &uri);
            heard.lock().expect("lock").push(Heard {
                method,
                uri,
                headers,
                body,
            });
            answer
        },
    );
    tokio::spawn(async move { axum::serve(listener, answers).await });
    url
}

/// 2024-01-01 00:00:00.
const YEAR: i64 = 1_704_067_200;

/// What a server with the metric `pump_pressure` answers.
fn answer(method: &Method, uri: &Uri) -> Response {
    let query = uri.query().unwrap_or_default();
    let success = |data: Value| axum::Json(json!({"status": "success", "data": data}));
    if query.contains("broken") {
        let error = json!({"status": "error", "errorType": "bad_data", "error": "parse error: unexpected end"});
        return (StatusCode::BAD_REQUEST, axum::Json(error)).into_response();
    }
    if query.contains("notjson") {
        return "<html>".into_response();
    }
    if query.contains("moved") {
        let to = [("location", "http://127.0.0.1:1/")];
        return (StatusCode::FOUND, to).into_response();
    }
    let pump = |instance: &str, job: &str| json!({"__name__": "pump_pressure", "instance": instance, "job": job});
    match (method.as_str(), uri.path()) {
        ("GET", "/api/v1/query_range") if query.contains("_over_time") => success(json!({
            "resultType": "matrix",
            "result": [
                {"metric": {"job": "north"}, "values": [[YEAR, "1.5"], [YEAR + 60, "2"]]},
                {"metric": {"job": "south"}, "values": [[YEAR, "NaN"]]},
            ],
        })),
        ("GET", "/api/v1/query_range") => success(json!({
            "resultType": "matrix",
            "result": [
                {"metric": pump("a:1", "north"), "values": [[YEAR, "1"], [1_704_067_215.5, "2.5"]]},
                {"metric": pump("b:1", "south"), "values": [[YEAR, "7"]]},
            ],
        })),
        ("GET", "/api/v1/query") => success(json!({
            "resultType": "vector",
            "result": [{"metric": pump("a:1", "north"), "value": [YEAR, "1"]}],
        })),
        ("GET", "/api/v1/query_exemplars") => success(json!([{
            "seriesLabels": pump("a:1", "north"),
            "exemplars": [{"labels": {"traceID": "t1"}, "value": "6", "timestamp": 1_600_096_945.479}],
        }])),
        ("GET", "/api/v1/labels") => success(json!(["__name__", "instance", "job"])),
        ("GET", "/api/v1/metadata") => success(json!({
            "pump_pressure": [{"type": "gauge", "help": "Pressure in bar", "unit": "bar"}],
        })),
        ("GET", "/api/v1/rules") => success(json!({"groups": [{"name": "g", "rules": []}]})),
        ("POST", "/api/v1/rules/ns") => {
            return (StatusCode::ACCEPTED, axum::Json(json!({"status": "success"}))).into_response();
        }
        ("GET", "/alertmanager/api/v2/receivers") => {
            return axum::Json(json!([{"name": "team"}])).into_response();
        }
        ("POST", "/alertmanager/api/v2/silences") => {
            return axum::Json(json!({"silenceID": "s-1"})).into_response();
        }
        ("DELETE", "/alertmanager/api/v2/silence/s%201") => return StatusCode::OK.into_response(),
        _ => return (StatusCode::NOT_FOUND, "no such path").into_response(),
    }
    .into_response()
}
