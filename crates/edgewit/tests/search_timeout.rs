//! A search stops at its `timeout`, and when its client leaves (ADR 0115), on one node: the binary, so its CPU time
//! is its own.

#[path = "common/cpu.rs"]
mod cpu;
#[path = "common/slow.rs"]
mod slow;

use std::{
    net::SocketAddr,
    process::Stdio,
    time::{Duration, Instant},
};

use edgewit_cluster::client::Client;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::{Child, Command};

struct Node {
    addr: SocketAddr,
    child: Child,
    client: Client,
    _dir: TempDir,
}

impl Node {
    /// A node with the slow search's documents in `slow`.
    async fn start() -> Self {
        // Another process may take the port before the node does.
        for _ in 0..5 {
            if let Some(node) = Self::try_start().await {
                let created = node.send(Method::PUT, "/slow", "").await;
                assert_eq!(created.expect("an answer").0, StatusCode::OK);
                let answer = node
                    .post("/slow/_bulk?refresh=true", &slow::documents())
                    .await;
                assert_eq!(answer["errors"], false);
                return node;
            }
        }
        panic!("the node ended at every start");
    }

    /// `None` when the node ended, as it does when its port was taken.
    async fn try_start() -> Option<Self> {
        let dir = tempfile::tempdir().expect("create temp dir");
        let addr = SocketAddr::from(([127, 0, 0, 1], edgewit_testkit_ports::free_port()));
        let child = Command::new(env!("CARGO_BIN_EXE_edgewit"))
            .env_clear()
            .env("EDGEWIT_DATA_DIR", dir.path())
            .env("EDGEWIT_BIND", addr.to_string())
            .env("DISABLE_SECURITY_PLUGIN", "true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn edgewit");
        let mut node = Self {
            addr,
            child,
            client: Client::new(None),
            _dir: dir,
        };
        let started = Instant::now();
        // The node answers before it has recovered, and refuses the index until then.
        while !matches!(
            node.try_post("/_refresh", "").await,
            Ok((StatusCode::OK, _))
        ) {
            if node.child.try_wait().expect("the node's status").is_some() {
                return None;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "never started");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Some(node)
    }

    async fn try_post(&self, path: &str, body: &str) -> Result<(StatusCode, Value), String> {
        self.send(Method::POST, path, body).await
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: &str,
    ) -> Result<(StatusCode, Value), String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/x-ndjson"),
        );
        let reply = self
            .client
            .send(
                &self.addr.to_string(),
                method,
                path,
                &headers,
                body.to_owned().into(),
                Duration::from_secs(60),
            )
            .await
            .map_err(|err| err.message)?;
        let body = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        Ok((reply.status, body))
    }

    async fn post(&self, path: &str, body: &str) -> Value {
        let (status, answer) = self.try_post(path, body).await.expect("an answer");
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    }

    fn cpu_ticks(&self) -> u64 {
        cpu::ticks(self.child.id().expect("a running node"))
    }

    /// Asserts that `search` fails once its `cancel_after_time_interval` is over (ADR 0358), wherever that comes from.
    async fn cancels(&self, search: &str) {
        let reason = |limit: &str| {
            json!(format!(
                "cancelled task with reason: Cancellation timeout of {limit} is expired"
            ))
        };
        let url = "/slow/_search?cancel_after_time_interval=200ms";
        let (status, answer) = self.try_post(url, search).await.expect("an answer");
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        let failure = &answer["error"]["failed_shards"][0]["reason"];
        assert_eq!(failure["type"], "task_cancelled_exception");
        assert_eq!(failure["reason"], reason("200ms"));

        let set = |limit: Value| {
            let body =
                json!({"transient": {"search.cancel_after_time_interval": limit}}).to_string();
            async move {
                let put = self.send(Method::PUT, "/_cluster/settings", &body);
                assert_eq!(put.await.expect("an answer").0, StatusCode::OK);
            }
        };
        set(json!("300ms")).await;
        let own = r#"{"cancel_after_time_interval": 200}"#;
        let timeout = slow::search(&json!({"timeout": "100ms"}));
        // One that stops in time still shows what it found, which may take a busy computer longer than the setting.
        let long = r#"{"cancel_after_time_interval": 60000}"#;
        let searches = format!("{own}\n{search}\n{{}}\n{search}\n{long}\n{timeout}\n");
        let answer = self.post("/slow/_msearch", &searches).await;
        set(Value::Null).await;
        let error = |at: usize| &answer["responses"][at]["error"]["failed_shards"][0]["reason"];
        assert_eq!(error(0)["reason"], reason("200ms"));
        assert_eq!(error(1)["reason"], reason("300ms"));
        assert_eq!(answer["responses"][2]["timed_out"], true);
    }

    /// Asserts that a delete, an update and a copy whose search runs out of time write nothing (ADR 0479).
    async fn writes_nothing_late(&self) {
        let search = json!({"query": {"match_all": {}}, "sort": "n", "timeout": "1ms"});
        let mut source = search.clone();
        source["index"] = "slow".into();
        let copy = json!({"source": source, "dest": {"index": "late"}});
        for (path, body) in [
            ("/slow/_delete_by_query", &search),
            ("/slow/_update_by_query", &search),
            ("/_reindex", &copy),
        ] {
            let answer = self.try_post(path, &body.to_string()).await;
            let (status, answer) = answer.expect("an answer");
            assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{path}: {answer}");
            assert_eq!(answer["timed_out"], true, "{path}: {answer}");
            assert_eq!(answer["total"], 0, "{path}: {answer}");
        }
        self.post("/slow/_refresh", "").await;
        let left = self.post("/slow/_count", "").await;
        assert_eq!(left["count"], slow::DOCS);
    }

    /// Sends `body` to `path` and leaves after half a second, then asserts that the node soon stops working on it.
    async fn leave(&self, path: &str, body: &str) {
        let left = tokio::time::timeout(Duration::from_millis(500), self.try_post(path, body));
        assert!(
            left.await.is_err(),
            "the search ended before its client left"
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
        let before = self.cpu_ticks();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let used = self.cpu_ticks() - before;
        assert!(used < 30, "{path} still used {used} ticks in a second");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_stops_at_its_timeout_and_when_its_client_leaves() {
    let node = Node::start().await;

    let started = Instant::now();
    let late = node
        .post("/slow/_search", &slow::search(&json!({"timeout": "1s"})))
        .await;
    let took = started.elapsed();
    assert_eq!(late["timed_out"], true);
    let found = late["hits"]["total"]["value"].as_u64().expect("a count");
    assert!(found > 0 && found < slow::DOCS as u64, "found {found}");
    assert!(took < Duration::from_secs(2), "took {took:?}");

    node.cancels(&slow::search(&json!({}))).await;
    node.writes_nothing_late().await;

    // The setting stands in for a request's `timeout`, and a request's own wins over it.
    let setting = json!({"transient": {"search.default_search_timeout": "200ms"}}).to_string();
    let put = node.send(Method::PUT, "/_cluster/settings", &setting).await;
    assert_eq!(put.expect("an answer").0, StatusCode::OK);
    let default = node.post("/slow/_search", &slow::search(&json!({}))).await;
    assert_eq!(default["timed_out"], true);
    // A count has no way to say it stopped early, so it always counts everything.
    let count = node.post("/slow/_count", "").await;
    assert_eq!(count["count"], slow::DOCS);

    let forever = slow::search(&json!({"timeout": "-1"}));
    node.leave("/slow/_search", &forever).await;
    node.leave(
        "/slow/_search?scroll=1m",
        &slow::search(&json!({"size": 1})),
    )
    .await;
    node.leave("/slow/_msearch", &format!("{{}}\n{forever}\n"))
        .await;
}
