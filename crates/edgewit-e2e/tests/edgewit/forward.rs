//! Forwarding to a real OpenSearch (ADR 0129): every create, update and delete arrives, across a stop of the target and
//! a crash of Edgewit, and a document OpenSearch cannot take stops the rule with OpenSearch's error.

use std::{collections::BTreeMap, fmt::Write as _, time::Duration};

use edgewit_e2e::{edgewit_image, opensearch_version};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use tokio::{process::Command, time::Instant};

use crate::container::Container;

/// How long a real OpenSearch may take to start.
const OPENSEARCH_STARTUP: Duration = Duration::from_mins(3);

/// How long the forwarded documents may take to arrive: a failed request is repeated up to a minute later.
const ARRIVAL: Duration = Duration::from_mins(3);

const RULE: &str = "/_edgewit/_forward/up";

/// Obviously fake.
const PASSWORD: &str = "changeme-Correct-Horse-7";

/// A network on which Edgewit finds OpenSearch as `central`, removed once the containers are gone.
struct Network(String);

impl Network {
    async fn create() -> Self {
        let name = format!("edgewit-forward-{}", std::process::id());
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

/// One of the two servers.
struct Server {
    container: Container,
    client: Client,
}

impl Server {
    async fn start(image: &str, args: &[&str]) -> Self {
        let security_off = [
            "-e",
            "DISABLE_SECURITY_PLUGIN=true",
            "-p",
            "127.0.0.1::9200",
        ];
        let container = Container::of(image, &[&security_off, args].concat(), &[]).await;
        let server = Self {
            container,
            client: Client::new(),
        };
        server.up().await;
        server
    }

    async fn up(&self) {
        let up = self
            .container
            .wait_for_root_within(9200, OPENSEARCH_STARTUP);
        up.await;
        // A server that starts again reads its indices first.
        let path = "/_cluster/health?wait_for_status=yellow&timeout=60s";
        self.ok(Method::GET, path, String::new()).await;
    }

    async fn send(&self, method: Method, path: &str, body: String) -> (StatusCode, Value) {
        // A container that was started again has another port.
        let port = self.container.host_port(9200).await;
        let response = self
            .client
            .request(method, format!("http://127.0.0.1:{port}{path}"))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap_or_else(|err| panic!("{path}: {err:?}"));
        let status = response.status();
        let text = response.text().await.expect("an answer");
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn ok(&self, method: Method, path: &str, body: String) -> Value {
        let (status, answer) = self.send(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// The documents of `index`, by id.
    async fn documents(&self, index: &str) -> BTreeMap<String, Value> {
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

/// Waits until the rule is as `done` wants it.
async fn rule_is(edgewit: &Server, done: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        let rule = edgewit.ok(Method::GET, RULE, String::new()).await;
        if done(&rule) {
            return rule;
        }
        assert!(
            started.elapsed() < ARRIVAL,
            "{rule}; logs:\n{}",
            edgewit.container.logs().await
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Waits until OpenSearch has the documents Edgewit has.
async fn arrived(edgewit: &Server, opensearch: &Server) -> usize {
    let ours = edgewit.documents("logs").await;
    let started = Instant::now();
    loop {
        let theirs = opensearch.documents("site7-logs").await;
        if ours == theirs {
            return ours.len();
        }
        if started.elapsed() > ARRIVAL {
            let rule = edgewit.ok(Method::GET, RULE, String::new()).await;
            panic!(
                "Edgewit has {} documents, OpenSearch {}: {rule}",
                ours.len(),
                theirs.len()
            );
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// 2,500 creates, updates and deletes of 1,000 documents, as part `part` of 4.
async fn write(edgewit: &Server, part: usize) {
    let mut lines = String::new();
    for n in part * 2500..(part + 1) * 2500 {
        let id = n * 7 % 1000 + 200 * part;
        let line = if n % 5 == 4 {
            writeln!(lines, "{}", json!({"delete": {"_id": id.to_string()}}))
        } else {
            let action = json!({"index": {"_id": id.to_string()}});
            writeln!(
                lines,
                "{action}\n{}",
                json!({"n": n, "word": "w".repeat(n % 40)})
            )
        };
        line.expect("write to a string");
    }
    let answer = edgewit.ok(Method::POST, "/logs/_bulk", lines).await;
    let errors = answer["items"].as_array().expect("items").iter();
    let errors: Vec<&Value> = errors
        .filter(|item| item["index"]["error"].is_object())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_index_arrives_in_opensearch_whatever_happens_on_the_way() {
    let network = Network::create().await;
    let image = format!("opensearchproject/opensearch:{}", opensearch_version());
    let opensearch = [
        "--network",
        &network.0,
        "--network-alias",
        "central",
        "-e",
        "discovery.type=single-node",
        "-e",
        "DISABLE_INSTALL_DEMO_CONFIG=true",
        "-e",
        "OPENSEARCH_JAVA_OPTS=-Xms512m -Xmx512m",
    ];
    let password = format!("EDGEWIT_FORWARD__TARGETS__CENTRAL__PASSWORD={PASSWORD}");
    let edgewit = [
        "--network",
        &network.0,
        "-e",
        "EDGEWIT_FORWARD__TARGETS__CENTRAL__URL=http://central:9200",
        "-e",
        "EDGEWIT_FORWARD__TARGETS__CENTRAL__USERNAME=edge",
        "-e",
        &password,
    ];
    let edgewit_image = edgewit_image();
    let (opensearch, edgewit) = tokio::join!(
        Server::start(&image, &opensearch),
        Server::start(&edgewit_image, &edgewit)
    );
    let settings = json!({"settings": {"number_of_shards": 3, "number_of_replicas": 0}});
    edgewit.ok(Method::PUT, "/logs", settings.to_string()).await;
    let rule = json!({"index": "logs", "target": "central", "target_index": "site7-{index}", "batch_size": 500});
    edgewit.ok(Method::PUT, RULE, rule.to_string()).await;

    write(&edgewit, 0).await;
    arrived(&edgewit, &opensearch).await;

    // The target is away while more is written, and Edgewit is killed meanwhile.
    opensearch.container.docker("stop", &["--time", "30"]).await;
    write(&edgewit, 1).await;
    edgewit
        .ok(Method::POST, "/logs/_refresh", String::new())
        .await;
    let waiting = rule_is(&edgewit, |rule| rule["status"] == "retrying").await;
    assert_eq!(waiting["indices"][0]["error"]["type"], "connect_exception");
    write(&edgewit, 2).await;
    edgewit
        .container
        .docker("kill", &["--signal", "KILL"])
        .await;
    edgewit.container.docker("start", &[]).await;
    edgewit.up().await;
    write(&edgewit, 3).await;
    opensearch.container.docker("start", &[]).await;
    opensearch.up().await;
    let count = arrived(&edgewit, &opensearch).await;
    assert!(count > 1000, "{count}");
    let settled = rule_is(&edgewit, |rule| rule["lag"] == 0).await;
    assert_eq!(settled["status"], "running", "{settled}");

    // OpenSearch mapped `n` as a number; here it is a word.
    let refused = json!({"n": "not a number"}).to_string();
    let path = "/open/_doc/a?refresh=true";
    edgewit.ok(Method::PUT, path, refused).await;
    let rule = json!({"index": "open", "target": "central", "target_index": "site7-logs"});
    edgewit.ok(Method::PUT, RULE, rule.to_string()).await;
    let stopped = rule_is(&edgewit, |rule| rule["status"] == "stopped").await;
    assert_eq!(
        stopped["indices"][0]["error"],
        json!({"type": "mapper_parsing_exception", "_id": "a",
            "reason": "failed to parse field [n] of type [long] in document with id 'a'. Preview of field's value: \
                       'not a number': For input string: \"not a number\""})
    );

    let logs = edgewit.container.logs().await;
    assert!(!logs.contains(PASSWORD), "the password is in the logs");
    assert!(!stopped.to_string().contains(PASSWORD), "{stopped}");
}
