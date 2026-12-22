//! A real server in a container, and the network on which two of them meet.

use std::{collections::BTreeMap, time::Duration};

use reqwest::{Client, Method, StatusCode};
use serde_json::Value;
use tokio::{process::Command, time::Instant};

use crate::container::Container;

/// How long a real OpenSearch may take to start.
const OPENSEARCH_STARTUP: Duration = Duration::from_mins(3);

/// A network on which containers find each other by name, removed once they are gone.
pub struct Network(pub String);

impl Network {
    /// A network of the test `purpose`.
    pub async fn create(purpose: &str) -> Self {
        let name = format!("edgewit-{purpose}-{}", std::process::id());
        let created = Command::new("docker")
            .args(["network", "create", &name])
            .status()
            .await
            .expect("run docker network create");
        assert!(created.success(), "docker network create {name}");
        Self(name)
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["network", "rm", &self.0])
            .output();
    }
}

/// An Edgewit or an OpenSearch.
pub struct Server {
    pub container: Container,
    client: Client,
    /// The user and password of every request, with security on.
    login: Option<(&'static str, &'static str)>,
}

impl Server {
    /// A container of `image`, once it answers; without a `login` its security is off.
    pub async fn start(
        image: &str,
        args: &[&str],
        login: Option<(&'static str, &'static str)>,
    ) -> Self {
        let security_off = format!("DISABLE_SECURITY_PLUGIN={}", login.is_none());
        let common = ["-e", &security_off, "-p", "127.0.0.1::9200"];
        let container = Container::of(image, &[&common, args].concat(), &[]).await;
        let server = Self {
            container,
            client: Client::new(),
            login,
        };
        server.up().await;
        server
    }

    /// Waits until the server has read its indices, after a start.
    pub async fn up(&self) {
        let up = self
            .container
            .wait_for_root_within(9200, OPENSEARCH_STARTUP);
        up.await;
        // OpenSearch's security refuses everyone until it has made its own index.
        let path = "/_cluster/health?wait_for_status=yellow&timeout=60s";
        let started = Instant::now();
        loop {
            let (status, answer) = self.send(Method::GET, path, String::new()).await;
            if status.is_success() {
                return;
            }
            assert!(
                started.elapsed() < OPENSEARCH_STARTUP,
                "{status} {answer}; logs:\n{}",
                self.container.logs().await
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    pub async fn send(&self, method: Method, path: &str, body: String) -> (StatusCode, Value) {
        // A container that was started again has another port.
        let port = self.container.host_port(9200).await;
        let url = format!("http://127.0.0.1:{port}{path}");
        let mut request = self.client.request(method, url);
        if let Some((user, password)) = self.login {
            request = request.basic_auth(user, Some(password));
        }
        let response = request
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap_or_else(|err| panic!("{path}: {err:?}"));
        let status = response.status();
        let text = response.text().await.expect("an answer");
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// The answer of a request that succeeds.
    pub async fn ok(&self, method: Method, path: &str, body: String) -> Value {
        let (status, answer) = self.send(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// The documents of `index`, by id.
    pub async fn documents(&self, index: &str) -> BTreeMap<String, Value> {
        let path = format!("/{index}/_refresh");
        let (status, _) = self.send(Method::POST, &path, String::new()).await;
        if status == StatusCode::NOT_FOUND {
            return BTreeMap::new();
        }
        let path = format!("/{index}/_search?size=10000");
        let found = self.ok(Method::GET, &path, String::new()).await;
        let hits = found["hits"]["hits"].as_array().expect("hits");
        hits.iter()
            .map(|hit| {
                let id = hit["_id"].as_str().expect("an id").to_owned();
                (id, hit["_source"].clone())
            })
            .collect()
    }
}
