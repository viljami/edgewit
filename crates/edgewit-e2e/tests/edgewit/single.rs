//! One container of Edgewit or OpenSearch without security, and requests to it that show its logs when they get no answer.

use std::time::Duration;

use edgewit_e2e::opensearch_version;
use reqwest::{Client, Method, StatusCode};
use serde_json::Value;

use crate::container::Container;

/// How long a real OpenSearch may take to start.
const OPENSEARCH_STARTUP: Duration = Duration::from_mins(3);

/// One container and how to reach it.
pub struct Server {
    pub container: Container,
    client: Client,
    base: String,
}

impl Server {
    pub async fn start(image: &str, args: &[&str]) -> Self {
        let args = [
            &[
                "-e",
                "DISABLE_SECURITY_PLUGIN=true",
                "-p",
                "127.0.0.1::9200",
            ],
            args,
        ]
        .concat();
        let container = Container::of(image, &args, &[]).await;
        container
            .wait_for_root_within(9200, OPENSEARCH_STARTUP)
            .await;
        let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
        let client = Client::builder()
            .timeout(Duration::from_mins(5))
            .build()
            .expect("a client");
        Self {
            container,
            client,
            base,
        }
    }

    /// A single real OpenSearch with `settings`.
    pub async fn opensearch(settings: &[&str]) -> Self {
        let image = format!("opensearchproject/opensearch:{}", opensearch_version());
        let java = [
            "-e",
            "discovery.type=single-node",
            "-e",
            "DISABLE_INSTALL_DEMO_CONFIG=true",
            "-e",
            "OPENSEARCH_JAVA_OPTS=-Xms512m -Xmx512m",
        ];
        Self::start(&image, &[settings, &java].concat()).await
    }

    pub async fn send(&self, method: Method, path: &str, body: String) -> (StatusCode, Value) {
        let request = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .body(body);
        let answer = async {
            let response = request.send().await?;
            let status = response.status();
            Ok::<_, reqwest::Error>((status, response.text().await?))
        };
        match answer.await {
            Ok((status, text)) => (status, serde_json::from_str(&text).unwrap_or(Value::Null)),
            Err(err) => panic!(
                "{method} {path}: {err:?}; logs:\n{}",
                self.container.logs().await
            ),
        }
    }

    pub async fn ok(&self, method: Method, path: &str, body: Value) -> Value {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let (status, answer) = self.send(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }
}
