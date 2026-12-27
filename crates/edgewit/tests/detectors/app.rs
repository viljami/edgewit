//! A node with its job, and readings of some hosts to watch.

use std::{
    fmt::Write as _,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{
    detectors::{Detectors, job},
    forward::run::Source,
    node::Node,
};
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const API: &str = "/_plugins/_anomaly_detection/detectors";

/// How long the job may take to do something.
const PATIENCE: Duration = Duration::from_secs(30);

pub struct App {
    server: TestServer,
}

/// The epoch milliseconds now.
pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    i64::try_from(since.expect("a time after 1970").as_millis())
        .expect("a time before the year 292 million")
}

/// A detector of the average of `v`, with `more` fields.
pub fn detector(more: &Value) -> Value {
    let mut detector = json!({
        "name": "d", "time_field": "t", "indices": ["readings"], "shingle_size": 4,
        "feature_attributes": [
            {"feature_name": "v", "feature_enabled": true, "aggregation_query": {"v": {"avg": {"field": "v"}}}}
        ],
        "detection_interval": {"period": {"interval": 1, "unit": "Seconds"}}
    });
    for (name, value) in more.as_object().expect("fields") {
        detector[name] = value.clone();
    }
    detector
}

/// What is measured in the second `at`: up and down between 8 and 12, and at the seconds `odd` far more.
pub fn reading(at: i64, odd: &[i64]) -> f64 {
    let usual = [8.0, 10.0, 12.0, 10.0][usize::try_from(at.rem_euclid(4)).expect("a small number")];
    if odd.contains(&at) {
        usual + 90.0
    } else {
        usual
    }
}

impl App {
    pub async fn start(data: &TempDir) -> Self {
        let app = Self::start_with(data.path(), Detectors::new());
        let body = json!({"mappings": {"properties": {
            "t": {"type": "date"}, "v": {"type": "double"}, "host": {"type": "keyword"}
        }}});
        app.ok("PUT /readings", Some(body)).await;
        app
    }

    /// A node with what `data` holds.
    pub fn start_with(data: &Path, detectors: Detectors) -> Self {
        let catalog = Catalog::open(data).expect("a catalog");
        let engine = Arc::new(Engine::new(Arc::new(catalog), data, 15 << 20));
        engine.recover().expect("what was there");
        let node = Arc::new(Node {
            data_dir: data.to_owned(),
            detectors: Arc::new(detectors),
            ..Node::default()
        });
        let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
        let source = Source {
            engine,
            node,
            cluster: None,
        };
        job::start(source, api.clone());
        Self {
            server: TestServer::new(api),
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

    /// Writes one reading of `host` for each second of `seconds`.
    pub async fn measure(&self, host: &str, seconds: std::ops::Range<i64>, odd: &[i64]) {
        let mut lines = String::new();
        for at in seconds {
            let reading = json!({"t": at * 1000 + 100, "v": reading(at, odd), "host": host});
            writeln!(lines, "{{\"index\":{{}}}}\n{reading}").expect("a line");
        }
        let request = self.server.post("/readings/_bulk?refresh=true").text(lines);
        let answer = request.content_type("application/x-ndjson").await;
        assert_eq!(answer.json::<Value>()["errors"], false, "{}", answer.text());
    }

    /// Makes a detector and answers its id.
    pub async fn detect(&self, more: &Value) -> String {
        let made = self.ok(&format!("POST {API}"), Some(detector(more))).await;
        made["_id"].as_str().expect("an id").to_owned()
    }

    /// Waits until the answer to `request` is as `wanted`, and answers it.
    pub async fn until(
        &self,
        request: &str,
        body: Option<Value>,
        wanted: impl Fn(&Value) -> bool,
    ) -> Value {
        let started = Instant::now();
        loop {
            let (_, answer) = self.call(request, body.clone()).await;
            if wanted(&answer) {
                return answer;
            }
            assert!(started.elapsed() < PATIENCE, "{request}: {answer}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Has the detector `id` look at the readings of `seconds`, and waits until it is done. The task at its end.
    pub async fn look_back(&self, id: &str, seconds: std::ops::Range<i64>) -> Value {
        let range = json!({"start_time": seconds.start * 1000, "end_time": seconds.end * 1000});
        self.ok(&format!("POST {API}/{id}/_start"), Some(range))
            .await;
        let get = format!("GET {API}/{id}?task=true");
        let is_done = |found: &Value| {
            let state = &found["historical_analysis_task"]["state"];
            state == "FINISHED" || state == "FAILED"
        };
        let mut found = self.until(&get, None, is_done).await;
        found["historical_analysis_task"].take()
    }

    /// The results with the most seconds ago first, that `query` finds. None before there is an index of them.
    pub async fn results(&self, query: Value) -> Vec<Value> {
        self.call(
            "POST /.opendistro-anomaly-results*/_refresh?expand_wildcards=all",
            None,
        )
        .await;
        let body = json!({"size": 1000, "query": query, "sort": [{"data_end_time": "asc"}]});
        let search = format!("POST {API}/results/_search");
        let (_, mut found) = self.call(&search, Some(body)).await;
        let hits = found["hits"]["hits"].as_array_mut().map(std::mem::take);
        let hits = hits.unwrap_or_default().into_iter();
        hits.map(|mut hit| hit["_source"].take()).collect()
    }
}

/// The second that each of the `results` ends with.
pub fn ends(results: &[Value]) -> Vec<i64> {
    let ends = results
        .iter()
        .filter_map(|result| result["data_end_time"].as_i64());
    ends.map(|end| end / 1000).collect()
}
