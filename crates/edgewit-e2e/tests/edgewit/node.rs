//! An Edgewit container on a named data volume of its own, restarted cleanly or with `kill -9` by the durability and
//! crash tests (spec §3).

use std::{
    hash::{BuildHasher, RandomState},
    process::Command,
    time::{Duration, Instant},
};

use reqwest::{Client, StatusCode};
use serde_json::Value;

use crate::container::Container;

/// A named Docker volume, removed on drop. Declare it after the [`Container`] that mounts it, so the container goes
/// first.
pub struct Volume(String);

impl Volume {
    fn new(prefix: &str) -> Self {
        let id = RandomState::new().hash_one(prefix);
        Self(format!("edgewit-{prefix}-{id:x}"))
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["volume", "rm", "-f", &self.0])
            .output();
    }
}

/// An Edgewit container on its own volume, and the URL it answers on (its host port changes on every start).
pub struct Node {
    pub container: Container,
    _volume: Volume,
    pub base: String,
    pub client: Client,
}

impl Node {
    pub async fn start(prefix: &str) -> Self {
        let volume = Volume::new(prefix);
        let mount = format!("{}:/data", volume.0);
        let container = Container::start(&["-v", &mount, "-p", "127.0.0.1::9200"], &[]).await;
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let mut node = Self {
            container,
            _volume: volume,
            base: String::new(),
            client,
        };
        node.wait_until_up().await;
        node
    }

    /// Waits for `GET /`, then for recovery to end (health no longer `red`, spec §3 D3), each within 30 s.
    pub async fn wait_until_up(&mut self) {
        assert_eq!(self.container.wait_for_root(9200).await, 200);
        self.base = format!("http://127.0.0.1:{}", self.container.host_port(9200).await);
        let started = Instant::now();
        loop {
            // Just after a restart a request can still fail to connect or time out: that is not yet recovered,
            // not a failure, until the 30 s are up.
            let health = match self.client.get(self.url("/_cluster/health")).send().await {
                Ok(response) => response.json().await.unwrap_or(Value::Null),
                Err(err) => Value::String(err.to_string()),
            };
            if matches!(health["status"].as_str(), Some("green" | "yellow")) {
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "still recovering after 30 s: {health}; logs:\n{}",
                self.container.logs().await
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// `docker stop` (or `docker kill --signal KILL`), then `docker start`, then waits up to 30 s for `GET /`.
    pub async fn restart(&mut self, kill: bool) {
        if kill {
            self.container.docker("kill", &["--signal", "KILL"]).await;
        } else {
            self.container.docker("stop", &[]).await;
        }
        self.container.docker("start", &[]).await;
        self.wait_until_up().await;
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// The status and JSON body (`null` when there is none) of one request.
    pub async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let mut request = self.client.request(method, self.url(path));
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = match request.send().await {
            Ok(response) => response,
            // Debug, for the cause: refused, reset or timed out. The logs say whether the node was up.
            Err(err) => panic!("{path}: {err:?}; logs:\n{}", self.container.logs().await),
        };
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    pub async fn ok(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Value {
        let (status, answer) = self.send(method.clone(), path, body).await;
        assert_eq!(status, StatusCode::OK, "{method} {path}: {answer}");
        answer
    }

    /// The index names `_cat/indices` lists, sorted.
    pub async fn listed(&self) -> Vec<String> {
        let rows = self
            .ok(reqwest::Method::GET, "/_cat/indices?format=json", None)
            .await;
        let mut names: Vec<String> = rows
            .as_array()
            .unwrap_or_else(|| panic!("not an array: {rows}"))
            .iter()
            .map(|row| row["index"].as_str().unwrap_or_default().to_owned())
            .collect();
        names.sort();
        names
    }

    /// The index's mappings, or `None` when it does not exist.
    pub async fn mapping(&self, name: &str) -> Option<Value> {
        let (status, body) = self
            .send(reqwest::Method::GET, &format!("/{name}/_mapping"), None)
            .await;
        match status {
            StatusCode::OK => Some(body[name]["mappings"].clone()),
            StatusCode::NOT_FOUND => None,
            other => panic!("GET /{name}/_mapping: {other} {body}"),
        }
    }
}

/// A delay of 50–1500 ms, different on every call.
pub fn random_delay() -> Duration {
    let random = RandomState::new().hash_one(Instant::now());
    Duration::from_millis(50 + random % 1451)
}
