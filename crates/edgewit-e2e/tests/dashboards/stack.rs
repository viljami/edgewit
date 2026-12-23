//! An OpenSearch Dashboards container on the host network, pointing at `EDGEWIT_URL`.

use std::time::Duration;

use edgewit_e2e::base_url;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::{process::Command, time::sleep};

/// The pinned image the test runs; `DASHBOARDS_IMAGE` overrides it.
const IMAGE: &str = "opensearchproject/opensearch-dashboards:3.10.0";
/// Startup budget: Dashboards creates and migrates its saved-objects index on first start.
const STARTUP: Duration = Duration::from_mins(4);

pub struct Dashboards {
    id: String,
    url: String,
    client: Client,
}

impl Dashboards {
    /// Starts Dashboards on a free port without the security plugin, and waits until it reports green: its
    /// saved-objects migrations ran on Edgewit.
    pub async fn start() -> Self {
        // Below the ports that the system gives to connections: one of those could take the port while Dashboards starts,
        // which takes a minute.
        let port = (20_000..30_000)
            .find(|port| std::net::TcpListener::bind(("127.0.0.1", *port)).is_ok())
            .expect("a free port");
        let image = std::env::var("DASHBOARDS_IMAGE").unwrap_or_else(|_| IMAGE.to_owned());
        let output = Command::new("docker")
            .args(["run", "-d", "--network", "host"])
            .args(["-e", &format!("OPENSEARCH_HOSTS=[\"{}\"]", base_url())])
            .args(["-e", "DISABLE_SECURITY_DASHBOARDS_PLUGIN=true"])
            .args(["-e", &format!("SERVER_PORT={port}")])
            .arg(image)
            .output()
            .await
            .expect("run docker");
        assert!(
            output.status.success(),
            "docker run: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let dashboards = Self {
            id: String::from_utf8(output.stdout).unwrap().trim().to_owned(),
            url: format!("http://127.0.0.1:{port}"),
            client: Client::new(),
        };
        dashboards.wait().await;
        dashboards
    }

    async fn wait(&self) {
        let deadline = tokio::time::Instant::now() + STARTUP;
        while tokio::time::Instant::now() < deadline {
            let status = self
                .client
                .get(format!("{}/api/status", self.url))
                .send()
                .await;
            if let Ok(response) = status
                && response.status() == StatusCode::OK
                && let Ok(body) = response.json::<Value>().await
                && body["status"]["overall"]["state"] == "green"
            {
                return;
            }
            sleep(Duration::from_secs(2)).await;
        }
        let logs = Command::new("docker")
            .args(["logs", "--tail", "100", &self.id])
            .output()
            .await
            .unwrap();
        self.remove().await;
        panic!(
            "Dashboards did not become green: {}",
            String::from_utf8_lossy(&logs.stdout)
        );
    }

    /// `GET path`: the status and the body.
    pub async fn get(&self, path: &str) -> (StatusCode, Value) {
        let response = self
            .client
            .get(format!("{}{path}", self.url))
            .send()
            .await
            .unwrap();
        (
            response.status(),
            response.json().await.unwrap_or(Value::Null),
        )
    }

    /// `method path` with a JSON body and Dashboards' `osd-xsrf` header: the status and the body.
    pub async fn send(&self, method: &str, path: &str, body: &Value) -> (StatusCode, Value) {
        let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let response = self
            .client
            .request(method, format!("{}{path}", self.url))
            .header("osd-xsrf", "true")
            .json(body)
            .send()
            .await
            .unwrap();
        (
            response.status(),
            response.json().await.unwrap_or(Value::Null),
        )
    }

    /// A search through Dashboards' own search service, as Discover and every visualization run it: the
    /// OpenSearch answer.
    pub async fn search(&self, index: &str, body: &Value) -> Value {
        let (status, answer) = self
            .send(
                "POST",
                "/internal/search/opensearch",
                &json!({"params": {"index": index, "body": body}}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer["rawResponse"].clone()
    }

    pub async fn stop(self) {
        self.remove().await;
    }

    async fn remove(&self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.id])
            .output()
            .await;
    }
}
