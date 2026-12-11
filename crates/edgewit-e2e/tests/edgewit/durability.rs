//! Index metadata survives a clean restart and `kill -9` (spec §3 D2 applied to metadata, §4). Every test runs a
//! container of its own on a named data volume, and removes both.

use std::{
    collections::BTreeMap,
    hash::{BuildHasher, RandomState},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use reqwest::{Client, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use crate::container::Container;

/// A named Docker volume, removed on drop. Declare it after the [`Container`] that mounts it, so the container goes
/// first.
struct Volume(String);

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
struct Node {
    container: Container,
    _volume: Volume,
    base: String,
    client: Client,
}

impl Node {
    async fn start(prefix: &str) -> Self {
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

    async fn wait_until_up(&mut self) {
        assert_eq!(self.container.wait_for_root(9200).await, 200);
        self.base = format!("http://127.0.0.1:{}", self.container.host_port(9200).await);
    }

    /// `docker stop` (or `docker kill --signal KILL`), then `docker start`, then waits up to 30 s for `GET /`.
    async fn restart(&mut self, kill: bool) {
        if kill {
            self.container.docker("kill", &["--signal", "KILL"]).await;
        } else {
            self.container.docker("stop", &[]).await;
        }
        self.container.docker("start", &[]).await;
        self.wait_until_up().await;
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// The status and JSON body (`null` when there is none) of one request.
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let mut request = self.client.request(method, self.url(path));
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .await
            .unwrap_or_else(|err| panic!("{path}: {err}"));
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn ok(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Value {
        let (status, answer) = self.send(method.clone(), path, body).await;
        assert_eq!(status, StatusCode::OK, "{method} {path}: {answer}");
        answer
    }

    /// The index names `_cat/indices` lists, sorted.
    async fn listed(&self) -> Vec<String> {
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
    async fn mapping(&self, name: &str) -> Option<Value> {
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

/// The AC1 mapping: every supported field type.
fn ac1_mappings() -> Value {
    json!({"dynamic": "strict", "properties": {
        "ts": {"type": "date"}, "lvl": {"type": "keyword"}, "n": {"type": "long"}, "i": {"type": "integer"},
        "s": {"type": "short"}, "b": {"type": "byte"}, "d": {"type": "double"}, "f": {"type": "float"},
        "ok": {"type": "boolean"}, "o": {"type": "object", "properties": {"x": {"type": "keyword"}}}
    }})
}

#[rstest]
#[case::clean_restart(false)]
#[case::kill_9(true)]
#[tokio::test]
async fn metadata_survives_restart(#[case] kill: bool) {
    use reqwest::Method;
    let mut node = Node::start("restart").await;
    let replicas = json!({"number_of_replicas": 0});
    node.ok(
        Method::PUT,
        "/a",
        Some(&json!({"settings": replicas, "mappings": ac1_mappings()})),
    )
    .await;
    node.ok(Method::PUT, "/b", None).await;
    let field = json!({"properties": {"host": {"type": "keyword"}}});
    node.ok(Method::PUT, "/a/_mapping", Some(&field)).await;
    node.ok(Method::DELETE, "/b", None).await;
    let c_body = json!({"settings": {"index": {"refresh_interval": "5s"}}});
    node.ok(Method::PUT, "/c", Some(&c_body)).await;
    let a_before = node.ok(Method::GET, "/a", None).await;
    let c_before = node.ok(Method::GET, "/c", None).await;

    node.restart(kill).await;

    let a_after = node.ok(Method::GET, "/a", None).await;
    let c_after = node.ok(Method::GET, "/c", None).await;
    assert_eq!(a_after, a_before);
    assert_eq!(
        a_after["a"]["mappings"]["properties"]["host"],
        json!({"type": "keyword"})
    );
    assert_eq!(c_after, c_before);
    assert_eq!(c_after["c"]["settings"]["index"]["refresh_interval"], "5s");
    let (b_status, _) = node.send(Method::HEAD, "/b", None).await;
    assert_eq!(b_status, StatusCode::NOT_FOUND);
    assert_eq!(node.listed().await, ["a", "c"]);
}

/// What the client knows: each index's acknowledged mappings (`None`: acknowledged deleted), and the operation in
/// flight as (index, before, after).
#[derive(Default)]
struct Model {
    acknowledged: BTreeMap<String, Option<Value>>,
    in_flight: Option<(String, Option<Value>, Option<Value>)>,
}

/// The fixed 3-field mapping each crash index starts with, as GET shows it.
fn crash_mappings() -> Value {
    json!({"dynamic": "strict", "properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "t": {"type": "date"}
    }})
}

fn with_added_field(mappings: &Value) -> Value {
    let mut mappings = mappings.clone();
    mappings["properties"]["added"] = json!({"type": "boolean"});
    mappings
}

/// One request and the index state it moves between.
struct Step {
    method: reqwest::Method,
    path: String,
    body: Option<Value>,
    before: Option<Value>,
    after: Option<Value>,
}

/// The steps for the `n`-th index (from 1): create it, add a field to every 2nd, delete every 3rd.
fn steps(name: &str, n: u32) -> Vec<Step> {
    let initial = crash_mappings();
    let mut current = Some(initial.clone());
    let mut steps = vec![Step {
        method: reqwest::Method::PUT,
        path: format!("/{name}"),
        body: Some(json!({"mappings": initial})),
        before: None,
        after: current.clone(),
    }];
    if n.is_multiple_of(2) {
        let extended = Some(with_added_field(&initial));
        steps.push(Step {
            method: reqwest::Method::PUT,
            path: format!("/{name}/_mapping"),
            body: Some(json!({"properties": {"added": {"type": "boolean"}}})),
            before: current,
            after: extended.clone(),
        });
        current = extended;
    }
    if n.is_multiple_of(3) {
        steps.push(Step {
            method: reqwest::Method::DELETE,
            path: format!("/{name}"),
            body: None,
            before: current,
            after: None,
        });
    }
    steps
}

/// Creates, extends and deletes indices one at a time until a request fails, recording every acknowledgement and
/// the request in flight.
async fn churn(client: Client, base: String, iteration: u32, model: Arc<Mutex<Model>>) {
    for n in 1.. {
        let name = format!("crash-{iteration}-{n}");
        for step in steps(&name, n) {
            model.lock().unwrap().in_flight = Some((name.clone(), step.before, step.after.clone()));
            let mut request = client.request(step.method, format!("{base}{}", step.path));
            if let Some(body) = &step.body {
                request = request.json(body);
            }
            match request.send().await {
                Ok(response) if response.status() == StatusCode::OK => {
                    let mut model = model.lock().unwrap();
                    model.acknowledged.insert(name.clone(), step.after);
                    model.in_flight = None;
                }
                _ => return,
            }
        }
    }
}

/// A delay of 50–1500 ms, different on every call.
fn random_delay() -> Duration {
    let random = RandomState::new().hash_one(std::time::Instant::now());
    Duration::from_millis(50 + random % 1451)
}

#[tokio::test]
async fn metadata_survives_repeated_kill_9() {
    let mut node = Node::start("crash").await;
    let model = Arc::new(Mutex::new(Model::default()));

    for iteration in 0..20 {
        let task = tokio::spawn(churn(
            node.client.clone(),
            node.base.clone(),
            iteration,
            model.clone(),
        ));
        tokio::time::sleep(random_delay()).await;
        node.container.docker("kill", &["--signal", "KILL"]).await;
        task.abort();
        let _ = task.await;
        node.container.docker("start", &[]).await;
        node.wait_until_up().await;

        let (acknowledged, in_flight) = {
            let mut model = model.lock().unwrap();
            (model.acknowledged.clone(), model.in_flight.take())
        };
        for (name, expected) in &acknowledged {
            if in_flight
                .as_ref()
                .is_some_and(|(flying, ..)| flying == name)
            {
                continue;
            }
            assert_eq!(
                &node.mapping(name).await,
                expected,
                "{name} after kill {iteration}"
            );
        }
        if let Some((name, before, after)) = in_flight {
            let actual = node.mapping(&name).await;
            assert!(
                actual == before || actual == after,
                "{name} in flight at kill {iteration}: {actual:?}"
            );
            model.lock().unwrap().acknowledged.insert(name, actual);
        }
        for name in node.listed().await {
            let mapping = node
                .mapping(&name)
                .await
                .unwrap_or_else(|| panic!("{name} listed but missing"));
            let initial = crash_mappings();
            assert!(
                mapping == initial || mapping == with_added_field(&initial),
                "{name} has a partial mapping after kill {iteration}: {mapping}"
            );
        }
    }
}
