//! A node with a few things to buy.

use std::{sync::Arc, time::Duration};

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{detectors::job, forward::run::Source, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::fixture;
use serde_json::{Value, json};
use tempfile::TempDir;

pub const API: &str = "/_plugins/_search_relevance";

pub struct App {
    server: TestServer,
    _data: TempDir,
}

/// A node with the things 1 and 2, a hat and a shoe.
#[fixture]
pub async fn app() -> App {
    let app = App::start();
    for (id, name) in [("1", "hat"), ("2", "shoe")] {
        let path = format!("PUT /shop/_doc/{id}?refresh=true");
        app.ok(&path, Some(json!({"name": name}))).await;
    }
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
        edgewit::relevance::job::start(source.clone());
        // It also lets the node ask itself.
        job::start(source, api.clone());
        Self {
            server: TestServer::new(api),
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

    /// Writes one of `things`: its id.
    pub async fn put(&self, things: &str, body: Value) -> String {
        let made = self.ok(&format!("PUT {API}/{things}"), Some(body)).await;
        let made = made.as_object().expect("an answer");
        let id = made.iter().find(|(name, _)| name.ends_with("_id"));
        let id = id.and_then(|(_, id)| id.as_str());
        id.expect("an id").to_owned()
    }

    /// A query set of `queries`.
    pub async fn set(&self, queries: &[&str]) -> String {
        let queries: Vec<Value> = queries
            .iter()
            .map(|text| json!({"queryText": text}))
            .collect();
        self.put(
            "query_sets",
            json!({"name": "words", "querySetQueries": queries}),
        )
        .await
    }

    /// A search configuration of the search `query` in the shop.
    pub async fn configuration(&self, query: &str) -> String {
        let configuration = json!({"name": "search", "index": "shop", "query": query});
        self.put("search_configurations", configuration).await
    }

    /// The document at `path`, once nothing works on it.
    pub async fn done(&self, path: &str) -> Value {
        for _ in 0..200 {
            let found = self.ok(&format!("GET {API}/{path}"), None).await;
            let document = &found["hits"]["hits"][0]["_source"];
            if document["status"] != "PROCESSING" {
                return document.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{path} takes too long");
    }
}
