//! `_plugins/_security_analytics` (ADR 0423), with the answers of OpenSearch 3.10.1.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::{alerting::run, forward::run::Source, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

mod correlations;
mod detectors;
mod found;
mod rules;

const PATH: &str = "/_plugins/_security_analytics";

/// How long the job may take to do something.
const PATIENCE: Duration = Duration::from_secs(20);

struct App {
    server: TestServer,
    _data: TempDir,
}

impl App {
    /// A node with its job, and the index `logins` with one failed sign-in.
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
        run::start(source, api.clone());
        let app = Self {
            server: TestServer::new(api),
            _data: data,
        };
        let who = json!({"type": "alias", "path": "user"});
        let mappings = json!({"properties": {"user": {"type": "keyword"}, "who": who}});
        app.ok("PUT /logins", Some(json!({"mappings": mappings})))
            .await;
        app.sign_in("0", "failed", "root").await;
        app
    }

    async fn send(&self, request: &str, body: Option<String>) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let path = match path.strip_prefix('~') {
            Some(path) => format!("{PATH}{path}"),
            None => path.to_owned(),
        };
        let mut request = self.server.method(method, &path);
        if let Some(body) = body {
            request = request.text(body).content_type("application/json");
        }
        let answer = request.await;
        let text = answer.text();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (answer.status_code(), body)
    }

    /// Sends JSON. A path that begins with `~` is one of the plugin.
    async fn call(&self, request: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.send(request, body.map(|body| body.to_string())).await
    }

    async fn ok(&self, request: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(request, body).await;
        assert!(status.is_success(), "{request}: {status} {answer}");
        answer
    }

    /// The status, the type and the reason of a refusal, and the type of what caused it.
    async fn refused(&self, request: &str, body: Option<Value>) -> (u16, String) {
        let (status, answer) = self.call(request, body).await;
        (status.as_u16(), refusal(&answer))
    }

    async fn sign_in(&self, id: &str, event: &str, user: &str) {
        let document = json!({"event": event, "user": user});
        self.ok(
            &format!("PUT /logins/_doc/{id}?refresh=true"),
            Some(document),
        )
        .await;
    }

    /// Adds a rule about `linux` with this detection, and answers its id.
    async fn rule(&self, title: &str, detection: &str) -> String {
        let request = "POST ~/rules?category=linux";
        let (status, made) = self.send(request, Some(sigma(title, detection))).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        id_of(&made)
    }

    /// Makes a detector that is on, and answers its id.
    async fn detector(&self, rules: &[&str]) -> String {
        let made = self
            .ok("POST ~/detectors", Some(detector("sign-ins", rules)))
            .await;
        id_of(&made)
    }

    /// The findings for `query` once there are `count`.
    async fn findings(&self, query: &str, count: usize) -> Vec<Value> {
        let request = format!("GET ~/findings/_search{query}");
        self.wait(&request, "findings", "total_findings", count)
            .await
    }

    /// The alerts for `query` once there are `count`.
    async fn alerts(&self, query: &str, count: usize) -> Vec<Value> {
        let request = format!("GET ~/alerts{query}");
        self.wait(&request, "alerts", "total_alerts", count).await
    }

    async fn wait(&self, request: &str, field: &str, total: &str, count: usize) -> Vec<Value> {
        let start = Instant::now();
        loop {
            let answer = self.ok(request, None).await;
            let found = answer[field].as_array().expect("a list");
            if found.len() == count {
                assert_eq!(answer[total], count);
                return found.clone();
            }
            assert!(start.elapsed() < PATIENCE, "{count} wanted: {answer}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn id_of(made: &Value) -> String {
    made["_id"].as_str().expect("an id").to_owned()
}

fn refusal(answer: &Value) -> String {
    let error = &answer["error"];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut told = format!("{}: {}", text(&error["type"]), text(&error["reason"]));
    if let Some(cause) = error["caused_by"]["type"].as_str() {
        assert_eq!(error["root_cause"][0]["type"], cause);
        told = format!("{told} < {cause}");
    }
    told
}

/// A Sigma rule with the lines `detection`.
fn sigma(title: &str, detection: &str) -> String {
    format!(
        "title: {title}
id: 25b9c01c-350d-4b95-bed1-836d04a4f324
description: Somebody tried a wrong password
status: experimental
author: ann
date: 2026/01/02
references:
  - https://example.com/rule
tags:
  - attack.initial_access
logsource:
  product: linux
detection:
{detection}
falsepositives:
  - Forgetful people
level: high
"
    )
}

/// The detection of failed events.
const FAILED: &str = "  one:\n    event: failed\n  condition: one";

/// A detector that looks at `logins` every second, and tells about what any of its rules finds.
fn detector(name: &str, rules: &[&str]) -> Value {
    let rules: Vec<Value> = rules.iter().map(|id| json!({"id": id})).collect();
    json!({
        "name": name,
        "detector_type": "linux",
        "enabled": true,
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"detector_input": {
            "description": "sshd",
            "indices": ["logins"],
            "custom_rules": rules,
            "pre_packaged_rules": [],
        }}],
        "triggers": [{
            "id": "t1",
            "name": "bad",
            "severity": "1",
            "types": ["linux"],
            "ids": [],
            "sev_levels": ["high"],
            "tags": [],
            "actions": [],
            "detection_types": ["rules"],
        }],
    })
}
