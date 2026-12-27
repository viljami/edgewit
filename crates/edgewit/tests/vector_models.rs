//! Trained models of vectors on a node of its own (ADR 0442). The comparison tests have the answers of OpenSearch; here is
//! what they cannot see, as other tests share their server.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{detectors, forward::run::Source, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

const PATH: &str = "/_plugins/_knn/models";
const STATS: &str = "/_plugins/_knn/stats/model_index_status,training_requests,training_errors";

struct App {
    server: TestServer,
    _data: TempDir,
}

/// A node with the index `train`, which has five vectors in `v` and five in the nested `parts.v`.
#[fixture]
async fn app() -> App {
    let data = tempfile::tempdir().expect("a directory");
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
    engine.recover().expect("an empty directory");
    let node = Arc::new(Node {
        id: "n1".to_owned(),
        data_dir: data.path().to_owned(),
        ..Node::default()
    });
    let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
    let source = Source {
        engine,
        node,
        cluster: None,
    };
    detectors::job::start(source, api.clone());
    let app = App {
        server: TestServer::new(api),
        _data: data,
    };
    let field = json!({"type": "knn_vector", "dimension": 2});
    let parts = json!({"type": "nested", "properties": {"v": field}});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": field, "parts": parts}}});
    app.ok(Method::PUT, "/train", body).await;
    for at in 0..5 {
        let path = format!("/train/_doc/{at}?refresh=true");
        let body = json!({"v": [at, 1], "parts": [{"v": [at, 1]}]});
        app.ok(Method::PUT, &path, body).await;
    }
    app
}

impl App {
    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let request = self.server.method(method, path);
        let answer = if body.is_null() {
            request.await
        } else {
            request.json(&body).await
        };
        let found = serde_json::from_str(&answer.text()).unwrap_or_default();
        (answer.status_code(), found)
    }

    async fn ok(&self, method: Method, path: &str, body: Value) -> Value {
        let (status, answer) = self.call(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// Trains the model `id` with the vectors of `field`, which has to have `clusters` of them.
    async fn train(&self, id: &str, field: &str, clusters: usize) -> Value {
        let method = json!({"name": "ivf", "parameters": {"nlist": clusters}});
        let body = json!({"training_index": "train", "training_field": field, "dimension": 2, "method": method});
        let path = format!("{PATH}/{id}/_train?preference=n1");
        self.ok(Method::POST, &path, body).await;
        self.ok(Method::GET, &format!("{PATH}/{id}"), Value::Null)
            .await
    }
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn before_the_first_model_there_is_no_index(#[future(awt)] app: App) {
    let told = app.ok(Method::GET, STATS, Value::Null).await;
    assert_eq!(told["model_index_status"], Value::Null);
    for (method, path, why) in [
        (Method::GET, "m", "Model [m] does not exist"),
        (
            Method::DELETE,
            "m",
            "Cannot delete model [m]. Model index [.opensearch-knn-models] does not exist",
        ),
        (
            Method::GET,
            "_search",
            "no such index [.opensearch-knn-models]",
        ),
    ] {
        let path = format!("{PATH}/{path}");
        let (status, answer) = app.call(method, &path, Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(answer["error"]["reason"], why);
    }
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn trainings_are_counted(#[future(awt)] app: App) {
    let model = app.train("a", "v", 5).await;
    assert_eq!(model["state"], "created", "{model}");
    assert_eq!(model["training_node_assignment"], "n1");
    assert_eq!(app.train("b", "parts.v", 5).await["state"], "created");
    assert_eq!(app.train("c", "parts.v", 6).await["state"], "failed");

    let told = app.ok(Method::GET, STATS, Value::Null).await;
    assert_eq!(told["model_index_status"], "GREEN");
    let counts = json!({"training_requests": 3, "training_errors": 1});
    assert_eq!(told["nodes"]["n1"], counts);

    let body = json!({"training_index": "train", "training_field": "v", "dimension": 2, "mode": "on_disk"});
    let made = app.ok(Method::POST, &format!("{PATH}/_train"), body).await;
    let id = made["model_id"].as_str().expect("an id");
    assert_eq!(id.len(), 20, "{id}");
    let found = app
        .ok(Method::GET, &format!("{PATH}/_search"), Value::Null)
        .await;
    assert_eq!(found["hits"]["total"]["value"], 4);
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_search_of_models_has_a_size(#[future(awt)] app: App) {
    app.train("a", "v", 5).await;
    for (size, expected) in [
        ("0", StatusCode::BAD_REQUEST),
        ("1", StatusCode::OK),
        ("1000", StatusCode::OK),
        ("1001", StatusCode::BAD_REQUEST),
    ] {
        let path = format!("{PATH}/_search?size={size}");
        let (status, answer) = app.call(Method::GET, &path, Value::Null).await;
        assert_eq!(status, expected, "{size}: {answer}");
    }
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn statistics_are_of_the_nodes_and_names_asked(#[future(awt)] app: App) {
    app.train("a", "v", 5).await;
    for path in [
        "stats",
        "n1/stats",
        "stats/training_requests",
        "n1/stats/training_requests",
    ] {
        let told = app
            .ok(Method::GET, &format!("/_plugins/_knn/{path}"), Value::Null)
            .await;
        assert_eq!(
            told["nodes"]["n1"]["training_requests"], 1,
            "{path}: {told}"
        );
        let is_whole = told["nodes"]["n1"]["hit_count"] == 0;
        assert_eq!(is_whole, path.ends_with("stats"), "{path}: {told}");
        assert_eq!(told.get("model_index_status").is_some(), is_whole, "{path}");
    }
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_search_of_models_has_a_query(#[future(awt)] app: App) {
    app.train("a", "v", 5).await;
    app.train("b", "v", 6).await;
    let body = json!({"query": {"term": {"state": "failed"}}});
    let path = format!("{PATH}/_search");
    let found = app.ok(Method::POST, &path, body).await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
    assert_eq!(found["hits"]["hits"][0]["_id"], "b");
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn models_that_cannot_be_read_are_not_taken_for_missing(#[future(awt)] app: App) {
    app.train("a", "v", 5).await;
    let close = "/.opensearch-knn-models/_close";
    app.ok(Method::POST, close, Value::Null).await;
    let path = format!("{PATH}/a");
    let (status, answer) = app.call(Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}
