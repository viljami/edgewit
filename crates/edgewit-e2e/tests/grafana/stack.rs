//! The Grafana side of the test: an index of log lines in Edgewit, and a Grafana container with an OpenSearch data
//! source pointing at it.

use std::{
    fmt::Write,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use edgewit_e2e::{base_url, opensearch_version};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::{process::Command, time::sleep};

/// The pinned Grafana and plugin versions the test runs.
const IMAGE: &str = "grafana/grafana:13.4.0";
const PLUGIN: &str = "grafana-opensearch-datasource";
const PLUGIN_VERSION: &str = "2.34.9";
/// The plugin's release for every platform, from GitHub, so the runner needs no access to grafana.com.
const PLUGIN_URL: &str = "https://github.com/grafana/opensearch-datasource/releases/download/v2.34.9/grafana-opensearch-datasource-2.34.9.zip";
/// An obviously fake admin password for the throwaway container.
const PASSWORD: &str = "changeme";
/// Startup budget, the plugin download included.
const STARTUP: Duration = Duration::from_mins(3);
const MINUTE: i64 = 60_000;

/// Six log lines five minutes apart, the last five minutes ago: (minutes ago, level, service, latency, message).
const LINES: [(i64, &str, &str, i64, &str); 6] = [
    (30, "info", "a", 10, "started"),
    (25, "error", "a", 30, "disk full"),
    (20, "info", "b", 20, "request served"),
    (15, "error", "b", 40, "timeout"),
    (10, "info", "a", 50, "request served"),
    (5, "warn", "b", 60, "slow request"),
];

fn now_millis() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// A fresh one-shard index of [`LINES`] in Edgewit.
pub async fn logs_index() -> String {
    let name = format!("grafana-{}", now_millis());
    let client = Client::new();
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "@timestamp": {"type": "date"}, "level": {"type": "keyword"}, "service": {"type": "keyword"},
            "latency": {"type": "long"}, "message": {"type": "text"},
        }},
    });
    let created = client
        .put(format!("{}/{name}", base_url()))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    let now = now_millis();
    let mut bulk = String::new();
    for (ago, level, service, latency, message) in LINES {
        let doc = json!({
            "@timestamp": now - ago * MINUTE, "level": level, "service": service, "latency": latency,
            "message": message,
        });
        writeln!(bulk, "{{\"index\":{{}}}}\n{doc}").unwrap();
    }
    let indexed = client
        .post(format!("{}/{name}/_bulk?refresh=true", base_url()))
        .header("content-type", "application/x-ndjson")
        .body(bulk)
        .send()
        .await
        .unwrap();
    assert_eq!(indexed.status(), StatusCode::OK);
    name
}

pub async fn delete_index(name: &str) {
    let _ = Client::new()
        .delete(format!("{}/{name}", base_url()))
        .send()
        .await;
}

/// A running Grafana container on the host network, with the data source `edgewit`.
pub struct Grafana {
    id: String,
    url: String,
    client: Client,
}

impl Grafana {
    /// Starts Grafana on a free port, waits for it, and adds the data source for `index`.
    pub async fn start(index: &str) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let image = std::env::var("GRAFANA_IMAGE").unwrap_or_else(|_| IMAGE.to_owned());
        let mut args: Vec<String> = ["run", "-d", "--network", "host"]
            .map(str::to_owned)
            .to_vec();
        for env in [
            format!("GF_SERVER_HTTP_PORT={port}"),
            format!("GF_SECURITY_ADMIN_PASSWORD={PASSWORD}"),
            "GF_ANALYTICS_REPORTING_ENABLED=false".to_owned(),
            "GF_ANALYTICS_CHECK_FOR_UPDATES=false".to_owned(),
        ] {
            args.extend(["-e".to_owned(), env]);
        }
        match std::env::var("GRAFANA_PLUGIN_DIR") {
            Ok(dir) => args.extend([
                "-v".to_owned(),
                format!("{dir}:/var/lib/grafana/plugins:ro"),
                "-e".to_owned(),
                format!("GF_PLUGINS_ALLOW_LOADING_UNSIGNED_PLUGINS={PLUGIN}"),
            ]),
            Err(_) => args.extend([
                "-e".to_owned(),
                format!("GF_PLUGINS_PREINSTALL_SYNC={PLUGIN}@{PLUGIN_VERSION}@{PLUGIN_URL}"),
            ]),
        }
        args.push(image);
        let output = Command::new("docker")
            .args(&args)
            .output()
            .await
            .expect("run docker");
        assert!(
            output.status.success(),
            "docker run: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let grafana = Self {
            id: String::from_utf8(output.stdout).unwrap().trim().to_owned(),
            url: format!("http://127.0.0.1:{port}"),
            client: Client::new(),
        };
        grafana.wait().await;
        let source = json!({
            "name": "Edgewit", "uid": "edgewit", "type": PLUGIN, "access": "proxy", "url": base_url(),
            "jsonData": {
                "database": index, "timeField": "@timestamp", "flavor": "opensearch",
                "version": opensearch_version(), "logMessageField": "message", "logLevelField": "level",
            },
        });
        let added = grafana.post("/api/datasources", &source).await;
        assert_eq!(added["datasource"]["uid"], "edgewit", "{added}");
        grafana
    }

    /// Waits until Grafana answers and has loaded the plugin.
    async fn wait(&self) {
        let deadline = tokio::time::Instant::now() + STARTUP;
        while tokio::time::Instant::now() < deadline {
            let plugin = self
                .client
                .get(format!("{}/api/plugins/{PLUGIN}/settings", self.url))
                .basic_auth("admin", Some(PASSWORD))
                .send()
                .await;
            if plugin.is_ok_and(|response| response.status() == StatusCode::OK) {
                return;
            }
            sleep(Duration::from_secs(1)).await;
        }
        let logs = Command::new("docker")
            .args(["logs", &self.id])
            .output()
            .await
            .unwrap();
        self.remove().await;
        panic!(
            "Grafana did not start: {}",
            String::from_utf8_lossy(&logs.stderr)
        );
    }

    pub async fn get(&self, path: &str) -> Value {
        let response = self
            .client
            .get(format!("{}{path}", self.url))
            .basic_auth("admin", Some(PASSWORD))
            .send();
        response.await.unwrap().json().await.unwrap()
    }

    async fn post(&self, path: &str, body: &Value) -> Value {
        let request = self
            .client
            .post(format!("{}{path}", self.url))
            .basic_auth("admin", Some(PASSWORD));
        request
            .json(body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    /// Runs one panel query over the last hour through Grafana's backend, as a dashboard or Explore does: its
    /// frames, or the error Grafana reports.
    pub async fn query(&self, model: &Value) -> Result<Vec<Value>, String> {
        let mut query = model.clone();
        query["refId"] = json!("A");
        query["datasource"] = json!({"uid": "edgewit"});
        query["timeField"] = json!("@timestamp");
        query["queryType"] = json!("lucene");
        let answer = self
            .post(
                "/api/ds/query",
                &json!({"from": "now-1h", "to": "now", "queries": [query]}),
            )
            .await;
        let result = &answer["results"]["A"];
        if let Some(error) = result["error"].as_str() {
            return Err(error.to_owned());
        }
        result["frames"]
            .as_array()
            .cloned()
            .ok_or_else(|| answer.to_string())
    }

    /// Evaluates an alert rule over the last hour, as the alerting scheduler does: the panel query, summed, and
    /// over 1. The sum.
    pub async fn evaluate_alert(&self, model: &Value) -> f64 {
        let mut query = model.clone();
        query["refId"] = json!("A");
        query["timeField"] = json!("@timestamp");
        query["queryType"] = json!("lucene");
        let rule = json!({
            "condition": "C",
            "data": [
                {"refId": "A", "datasourceUid": "edgewit", "relativeTimeRange": {"from": 3600, "to": 0}, "model": query},
                {"refId": "B", "datasourceUid": "__expr__", "model": {"refId": "B", "type": "reduce", "expression": "A", "reducer": "sum"}},
                {"refId": "C", "datasourceUid": "__expr__", "model": {
                    "refId": "C", "type": "threshold", "expression": "B",
                    "conditions": [{"evaluator": {"type": "gt", "params": [1]}}],
                }},
            ],
        });
        let answer = self.post("/api/v1/eval", &rule).await;
        let firing = &answer["results"]["C"]["frames"][0]["data"]["values"][0][0];
        assert_eq!(firing, 1, "the rule fires: {answer}");
        answer["results"]["B"]["frames"][0]["data"]["values"][0][0]
            .as_f64()
            .unwrap_or_else(|| panic!("{answer}"))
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
