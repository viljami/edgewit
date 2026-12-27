//! A node with a store of features, and films to rank.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{detectors::job, forward::run::Source, indexed_shapes, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::fixture;
use serde_json::{Value, json};
use tempfile::TempDir;

pub struct App {
    server: TestServer,
    _data: TempDir,
}

/// A query that gives `score` to the films with a number from `from`.
pub fn from(from: i64, score: &Value) -> Value {
    json!({"constant_score": {"filter": {"range": {"n": {"gte": from}}}, "boost": score}})
}

/// A node with the films 0, 1 and 2, and a store with the feature `one`, which scores 2 from film 1, and the set `s`
/// of it and `two`, which scores a parameter for film 2.
#[fixture]
pub async fn app() -> App {
    let app = App::start();
    for n in 0..3 {
        let path = format!("PUT /films/_doc/{n}");
        app.ok(&path, Some(json!({"n": n}))).await;
    }
    app.ok("POST /films/_refresh", None).await;
    app.ok("PUT /_ltr", None).await;
    let one = json!({"name": "one", "template": from(1, &json!(2))});
    let two = json!({"name": "two", "params": ["much"], "template": from(2, &json!("{{much}}"))});
    app.ok("PUT /_ltr/_feature/one", Some(json!({"feature": one})))
        .await;
    let set = json!({"featureset": {"features": [one, two]}});
    app.ok("PUT /_ltr/_featureset/s", Some(set)).await;
    app
}

impl App {
    fn start() -> Self {
        let data = tempfile::tempdir().expect("a directory");
        let catalog = Catalog::open(data.path()).expect("a catalog");
        let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
        engine.recover().expect("an empty node");
        let node = Arc::new(Node {
            data_dir: data.path().to_owned(),
            ..Node::default()
        });
        let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
        let source = Source {
            engine,
            node: Arc::clone(&node),
            cluster: None,
        };
        job::start(source, api.clone());
        Self {
            server: TestServer::new(indexed_shapes::layer(api, node)),
            _data: data,
        }
    }

    pub async fn call(&self, request: &str, body: Option<Value>) -> (StatusCode, Value) {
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

    pub async fn ok(&self, request: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(request, body).await;
        assert!(status.is_success(), "{request}: {status} {answer}");
        answer
    }

    /// The status, and the reason of the error or the whole answer.
    pub async fn refused(&self, request: &str, body: Option<Value>) -> (u16, String) {
        let (status, answer) = self.call(request, body).await;
        let reason = answer["error"]["reason"].as_str().map(str::to_owned);
        (
            status.as_u16(),
            reason.unwrap_or_else(|| answer.to_string()),
        )
    }

    /// The names of the features of the set `s`.
    pub async fn features(&self) -> Vec<String> {
        let set = self.ok("GET /_ltr/_featureset/s", None).await;
        let features = set["_source"]["featureset"]["features"].as_array();
        let names = features.into_iter().flatten();
        names
            .filter_map(|feature| feature["name"].as_str().map(str::to_owned))
            .collect()
    }

    /// Makes the model `m`, which weighs the features of the set, with `more` in the body.
    pub async fn model(&self, more: &Value, params: &str) -> (StatusCode, Value) {
        let model = json!({"type": "model/linear", "definition": {"one": 1, "two": 10}});
        let mut body = json!({"model": {"name": "m", "model": model}});
        let more = more.as_object().expect("fields").clone();
        body.as_object_mut().expect("a body").extend(more);
        let path = format!("POST /_ltr/_featureset/s/_createmodel{params}");
        self.call(&path, Some(body)).await
    }
}
