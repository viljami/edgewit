//! `_plugins/_transform` (ADR 0321): what the runs write. The answers of the API are compared with those of OpenSearch in
//! the compatibility tests.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{forward::run::Source, node::Node, transforms::job};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

const API: &str = "/_plugins/_transform";

/// How long the job may take to do something.
const PATIENCE: Duration = Duration::from_secs(20);

struct App {
    server: TestServer,
    _data: TempDir,
}

impl App {
    /// A node with its job, and `sales` in two shards: three of the shop `a`, one of `b`, and one without a shop.
    async fn start() -> Self {
        let data = tempfile::tempdir().expect("a directory");
        let catalog = Catalog::open(data.path()).expect("a catalog");
        let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
        engine.recover().expect("an empty directory");
        let node = Arc::new(Node {
            data_dir: data.path().to_owned(),
            ..Node::default()
        });
        let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
        let source = Source {
            engine,
            node,
            cluster: None,
        };
        job::start(source, api.clone());
        let app = Self {
            server: TestServer::new(api),
            _data: data,
        };
        app.create_sales().await;
        for (id, shop, price) in [("1", "a", 1), ("2", "a", 2), ("3", "b", 5), ("4", "a", 3)] {
            app.sell(id, json!({"shop": shop, "price": price})).await;
        }
        app.sell("5", json!({"price": 9})).await;
        app
    }

    async fn create_sales(&self) {
        let body = json!({
            "settings": {"number_of_shards": 2},
            "mappings": {"properties": {
                "shop": {"type": "keyword"}, "price": {"type": "integer"}, "at": {"type": "date"}
            }},
        });
        self.ok("PUT /sales", Some(body)).await;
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

    async fn sell(&self, id: &str, sale: Value) {
        self.ok(&format!("PUT /sales/_doc/{id}?refresh=true"), Some(sale))
            .await;
    }

    /// Waits until the explanation of the transform `t` is as `wanted`, and answers it.
    async fn until(&self, wanted: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        loop {
            let mut explained = self.ok(&format!("GET {API}/t/_explain"), None).await;
            let found = explained["t"]["transform_metadata"].take();
            if wanted(&found) {
                return found;
            }
            assert!(started.elapsed() < PATIENCE, "{found}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Waits until the transform `t` has covered all of its source.
    async fn until_done(&self) -> Value {
        self.until(|found| {
            let behind = found["continuous_stats"]["documents_behind"].as_object();
            let is_covered = |behind: &serde_json::Map<String, Value>| {
                behind.values().all(|number| *number == json!(0))
            };
            found["status"] == "started" && behind.is_some_and(is_covered)
        })
        .await
    }

    /// The documents that `shops` has: for each shop the sum of its prices and the number of its sales.
    async fn shops(&self) -> Vec<(Value, f64, u64)> {
        self.ok("POST /shops/_refresh", None).await;
        let found = self.ok("GET /shops/_search?size=100", None).await;
        let hits = found["hits"]["hits"].as_array().expect("hits");
        let shop = |hit: &Value| {
            let source = &hit["_source"];
            let sum = source["sum"].as_f64().expect("a sum");
            let count = source["transform._doc_count"].as_u64().expect("a count");
            (source["shop"].clone(), sum, count)
        };
        let mut shops: Vec<_> = hits.iter().map(shop).collect();
        shops.sort_by_key(|(shop, ..)| shop.to_string());
        shops
    }
}

/// Sums the prices of each shop every second, one bucket a page.
fn by_shop(changes: &Value) -> Value {
    let mut transform = json!({
        "schedule": {"interval": {"period": 1, "unit": "Seconds", "start_time": 0}},
        "description": "sales by shop",
        "source_index": "sales",
        "target_index": "shops",
        "page_size": 1,
        "groups": [{"terms": {"source_field": "shop"}}],
        "aggregations": {"sum": {"sum": {"field": "price"}}},
    });
    for (name, value) in changes.as_object().expect("changes") {
        transform[name] = value.clone();
    }
    json!({ "transform": transform })
}

#[tokio::test]
async fn a_transform_runs_once_and_turns_itself_off() {
    let app = App::start().await;
    app.ok(&format!("PUT {API}/t"), Some(by_shop(&json!({}))))
        .await;
    let done = app.until(|found| found["status"] == "finished").await;
    assert_eq!(
        app.shops().await,
        [
            (json!("a"), 6.0, 3),
            (json!("b"), 5.0, 1),
            (json!(null), 9.0, 1)
        ]
    );
    let stats = &done["stats"];
    assert_eq!(
        [
            &stats["pages_processed"],
            &stats["documents_processed"],
            &stats["documents_indexed"]
        ],
        [&json!(4), &json!(5), &json!(3)]
    );
    let shown = app.ok(&format!("GET {API}/t"), None).await;
    assert_eq!(shown["_version"], 3, "{shown}");
    assert_eq!(shown["transform"]["enabled"], false, "{shown}");
    assert!(shown["transform"]["metadata_id"].is_string(), "{shown}");
}

/// Its documents are replaced, not written a second time.
#[tokio::test]
async fn a_finished_transform_runs_again_after_a_start() {
    let app = App::start().await;
    app.ok(&format!("PUT {API}/t"), Some(by_shop(&json!({}))))
        .await;
    app.until(|found| found["status"] == "finished").await;
    app.sell("6", json!({"shop": "b", "price": 1})).await;
    app.ok(&format!("POST {API}/t/_start"), None).await;
    app.until(|found| found["stats"]["documents_processed"] == 11)
        .await;
    assert_eq!(app.shops().await[1], (json!("b"), 6.0, 2));
    assert_eq!(app.shops().await.len(), 3);
}

#[tokio::test]
async fn a_continuous_transform_makes_only_the_changed_buckets_anew() {
    let app = App::start().await;
    let transform = by_shop(&json!({"continuous": true}));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    let first = app.until_done().await;
    assert_eq!(first["stats"]["documents_indexed"], 3, "{first}");

    // A new sale, a new shop, and one more without a shop. The shop `a` has nothing new.
    app.sell("6", json!({"shop": "b", "price": 1})).await;
    app.sell("7", json!({"shop": "c", "price": 4})).await;
    app.sell("8", json!({"price": 1})).await;
    app.until_done().await;
    app.until(|found| found["stats"]["documents_indexed"].as_u64() >= Some(6))
        .await;
    let second = app.until_done().await;
    assert_eq!(second["stats"]["documents_indexed"], 6, "{second}");
    assert_eq!(
        app.shops().await,
        [
            (json!("a"), 6.0, 3),
            (json!("b"), 6.0, 2),
            (json!("c"), 4.0, 1),
            (json!(null), 10.0, 2)
        ]
    );
}

#[tokio::test]
async fn a_continuous_transform_groups_by_time_and_numbers() {
    let app = App::start().await;
    let transform = by_shop(&json!({
        "continuous": true,
        "groups": [
            {"date_histogram": {
                "source_field": "at", "calendar_interval": "1d", "timezone": "Europe/Helsinki", "format": "yyyy-MM-dd"
            }},
            {"histogram": {"source_field": "price", "interval": 10}},
        ],
        "data_selection_query": {"exists": {"field": "at"}},
    }));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    app.until_done().await;
    // The last hour of the first day in Helsinki, and the first of the next.
    for (id, at, price) in [
        ("a", "2026-01-01T21:30:00Z", 9),
        ("b", "2026-01-01T22:00:00Z", 10),
        ("c", "2026-01-01T22:30:00Z", 11),
    ] {
        app.sell(id, json!({"at": at, "price": price})).await;
        app.until_done().await;
    }
    app.ok("POST /shops/_refresh", None).await;
    let found = app.ok("GET /shops/_search", None).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let mut buckets: Vec<_> = hits
        .iter()
        .map(|hit| {
            let source = &hit["_source"];
            [&source["at"], &source["price"], &source["sum"]].map(ToString::to_string)
        })
        .collect();
    buckets.sort();
    assert_eq!(
        buckets,
        [
            [r#""2026-01-01""#, "0.0", "9.0"],
            [r#""2026-01-02""#, "10.0", "21.0"]
        ]
    );
}

/// An index with the name of the old one counts its operations from the start again.
#[tokio::test]
async fn a_source_that_was_made_anew_is_read_from_its_start() {
    let app = App::start().await;
    let transform = by_shop(&json!({"continuous": true}));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    app.until_done().await;
    app.ok(&format!("POST {API}/t/_stop"), None).await;
    app.ok("DELETE /sales", None).await;
    app.create_sales().await;
    app.sell("1", json!({"shop": "b", "price": 7})).await;
    app.ok(&format!("POST {API}/t/_start"), None).await;
    app.until(|found| found["stats"]["documents_indexed"] == 4)
        .await;
    assert_eq!(app.shops().await[1], (json!("b"), 7.0, 1));
}

#[tokio::test]
async fn a_stopped_transform_does_not_run() {
    let app = App::start().await;
    let transform = by_shop(&json!({"continuous": true}));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    app.until_done().await;
    app.ok(&format!("POST {API}/t/_stop"), None).await;
    app.sell("6", json!({"shop": "b", "price": 1})).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let stopped = app.until(|found| found["status"] == "stopped").await;
    let behind = &stopped["continuous_stats"]["documents_behind"]["sales"];
    assert_ne!(*behind, json!(0), "{stopped}");
    assert_eq!(app.shops().await[1], (json!("b"), 5.0, 1));
    app.ok(&format!("POST {API}/t/_start"), None).await;
    app.until_done().await;
    assert_eq!(app.shops().await[1], (json!("b"), 6.0, 2));
}

#[rstest]
#[case::no_source(
    "DELETE /sales",
    None,
    "Failed validation - [No specified source index exist in the cluster]"
)]
#[case::a_target_that_refuses(
    "PUT /shops",
    Some(json!({"mappings": {"properties": {"sum": {"type": "ip"}}}})),
    "Failed to index the documents: "
)]
#[tokio::test]
async fn a_run_that_fails_says_why_and_turns_the_transform_off(
    #[case] request: &str,
    #[case] body: Option<Value>,
    #[case] reason: &str,
) {
    let app = App::start().await;
    let transform = by_shop(&json!({"enabled": false}));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    app.ok(request, body).await;
    app.ok(&format!("POST {API}/t/_start"), None).await;
    let failed = app.until(|found| found["status"] == "failed").await;
    let found = failed["failure_reason"].as_str().expect("a reason");
    assert!(found.starts_with(reason), "{found}");
    let shown = app.ok(&format!("GET {API}/t"), None).await;
    assert_eq!(shown["transform"]["enabled"], false, "{shown}");
}

/// A failed transform keeps what it did, and runs again once somebody starts it.
#[tokio::test]
async fn a_failed_transform_can_be_started_again() {
    let app = App::start().await;
    let transform = by_shop(&json!({"enabled": false}));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    let refusing = json!({"mappings": {"properties": {"sum": {"type": "ip"}}}});
    app.ok("PUT /shops", Some(refusing)).await;
    app.ok(&format!("POST {API}/t/_start"), None).await;
    app.until(|found| found["status"] == "failed").await;
    app.ok("DELETE /shops", None).await;
    app.ok(&format!("POST {API}/t/_start"), None).await;
    let done = app.until(|found| found["status"] == "finished").await;
    assert_eq!(done["failure_reason"], Value::Null);
    assert_eq!(app.shops().await.len(), 3);
}

/// The run uses the transform as it is when it is due.
#[tokio::test]
async fn an_updated_transform_goes_on_with_what_it_covered() {
    let app = App::start().await;
    let transform = by_shop(&json!({"continuous": true}));
    app.ok(&format!("PUT {API}/t"), Some(transform)).await;
    app.until_done().await;
    let shown = app.ok(&format!("GET {API}/t"), None).await;
    let seq_no = &shown["_seq_no"];
    let update = by_shop(&json!({"continuous": true, "page_size": 5, "description": "new"}));
    let updated = app
        .ok(
            &format!("PUT {API}/t?if_seq_no={seq_no}&if_primary_term=1"),
            Some(update),
        )
        .await;
    assert_eq!(updated["transform"]["page_size"], 5, "{updated}");
    app.sell("6", json!({"shop": "b", "price": 1})).await;
    app.until(|found| found["stats"]["documents_indexed"] == 4)
        .await;
    assert_eq!(app.shops().await[1], (json!("b"), 6.0, 2));
}
