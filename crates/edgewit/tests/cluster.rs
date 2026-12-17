//! A cluster of real `edgewit` processes on loopback (ADR 0022): three cluster-manager-eligible data nodes and one
//! coordinating-only node, formed from seed hosts and `cluster.initial_cluster_manager_nodes`.

use std::{
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use edgewit_cluster::client::Client;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    process::{Child, Command},
    sync::{Mutex, MutexGuard},
};

/// How long a cluster may take to form, elect a manager, or notice a node is gone.
const SETTLE: Duration = Duration::from_secs(60);

/// One node: its name, ports, data directory, and process while it runs.
struct Node {
    name: String,
    http: SocketAddr,
    transport: u16,
    data_dir: PathBuf,
    roles: &'static str,
    child: Option<Child>,
}

/// The nodes and the client that talks to them.
struct Cluster {
    nodes: Vec<Node>,
    seeds: String,
    name: String,
    client: Client,
    _dir: TempDir,
    _serial: MutexGuard<'static, ()>,
}

/// One cluster at a time: a port picked by [`free_port`] stays free only until a process binds it, and a node of
/// another test's cluster must not take it.
static SERIAL: Mutex<()> = Mutex::const_new(());

/// `count` distinct ports nothing listens on right now: all are held until all are picked, so none repeats.
fn free_ports(count: usize) -> Vec<u16> {
    let held: Vec<TcpListener> = (0..count)
        .map(|_| TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port"))
        .collect();
    held.iter()
        .map(|listener| listener.local_addr().expect("a bound address").port())
        .collect()
}

impl Cluster {
    /// Starts `n1`..`n3` (cluster managers and data) and `c1` (coordinating only).
    async fn start() -> Self {
        let serial = SERIAL.lock().await;
        let dir = tempfile::tempdir().expect("create temp dir");
        // Its own cluster name, so a node of no other cluster can join it.
        let name = dir
            .path()
            .file_name()
            .map(|name| name.to_string_lossy().replace('.', "-"))
            .expect("a temp dir name");
        let mut ports = free_ports(8).into_iter();
        let mut nodes: Vec<Node> = ["n1", "n2", "n3", "c1"]
            .into_iter()
            .map(|name| Node {
                name: name.to_owned(),
                http: SocketAddr::from(([127, 0, 0, 1], ports.next().unwrap_or_default())),
                transport: ports.next().unwrap_or_default(),
                data_dir: dir.path().join(name),
                roles: if name == "c1" {
                    ""
                } else {
                    "cluster_manager,data"
                },
                child: None,
            })
            .collect();
        let seeds = nodes
            .iter()
            .take(3)
            .map(|node| format!("127.0.0.1:{}", node.transport))
            .collect::<Vec<_>>()
            .join(",");
        for node in &mut nodes {
            node.child = Some(spawn(node, &seeds, &name));
        }
        let cluster = Self {
            nodes,
            seeds,
            name,
            client: Client::new(None),
            _dir: dir,
            _serial: serial,
        };
        cluster.wait_for_nodes(0, 4).await;
        cluster
    }

    fn node(&self, name: &str) -> usize {
        self.nodes
            .iter()
            .position(|node| node.name == name)
            .expect("a node of the cluster")
    }

    /// `method path` with a JSON or NDJSON `body` on node `at`: the status and the parsed answer, or why the node
    /// did not answer.
    async fn try_call(
        &self,
        at: usize,
        method: Method,
        path: &str,
        body: Option<&str>,
    ) -> Result<(StatusCode, Value), String> {
        let mut headers = HeaderMap::new();
        let kind = if path.contains("_bulk") {
            "application/x-ndjson"
        } else {
            "application/json"
        };
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        let reply = self
            .client
            .send(
                &self.nodes[at].http.to_string(),
                method,
                path,
                &headers,
                body.unwrap_or_default().to_owned().into(),
                SETTLE,
            )
            .await
            .map_err(|err| format!("{} {path}: {}", self.nodes[at].name, err.message))?;
        let value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        Ok((reply.status, value))
    }

    async fn call(
        &self,
        at: usize,
        method: Method,
        path: &str,
        body: Option<&str>,
    ) -> (StatusCode, Value) {
        self.try_call(at, method, path, body)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    async fn get(&self, at: usize, path: &str) -> Value {
        let (status, body) = self.call(at, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
        body
    }

    /// Polls `GET path` on node `at` until `done` holds for the answer.
    async fn wait(&self, at: usize, path: &str, done: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + SETTLE;
        loop {
            let answer = self.try_call(at, Method::GET, path, None).await;
            if let Ok((_, body)) = &answer
                && done(body)
            {
                return body.clone();
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "GET {path} never settled: {answer:?}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn wait_for_nodes(&self, at: usize, count: u64) -> Value {
        self.wait(at, "/_cluster/health", |health| {
            health["number_of_nodes"] == count
        })
        .await
    }

    /// The name of the elected cluster manager, as node `at` sees it.
    async fn manager(&self, at: usize) -> String {
        let nodes = self
            .get(at, "/_cat/nodes?format=json&h=name,cluster_manager")
            .await;
        nodes
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["cluster_manager"] == "*"))
            .and_then(|row| row["name"].as_str())
            .expect("an elected cluster manager")
            .to_owned()
    }

    async fn stop(&mut self, at: usize) {
        let mut child = self.nodes[at].child.take().expect("a running node");
        child.kill().await.expect("kill the node");
    }

    fn restart(&mut self, at: usize) {
        let child = spawn(&self.nodes[at], &self.seeds, &self.name);
        self.nodes[at].child = Some(child);
    }
}

/// Starts the binary for `node`, configured by the OpenSearch image's variables.
fn spawn(node: &Node, seeds: &str, cluster: &str) -> Child {
    let data_dir: &Path = &node.data_dir;
    Command::new(env!("CARGO_BIN_EXE_edgewit"))
        .env_clear()
        .env("EDGEWIT_DATA_DIR", data_dir)
        .env("EDGEWIT_BIND", node.http.to_string())
        .env("cluster.name", cluster)
        .env("node.name", &node.name)
        .env("node.roles", node.roles)
        .env("transport.host", "127.0.0.1")
        .env("transport.port", node.transport.to_string())
        .env("discovery.seed_hosts", seeds)
        .env("cluster.initial_cluster_manager_nodes", "n1,n2,n3")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log_file(&node.data_dir))
        .kill_on_drop(true)
        .spawn()
        .expect("spawn edgewit")
}

/// Where a node's output goes: `<data_dir>.log`, kept for the next start of the node, so a failure can be read.
fn log_file(data_dir: &Path) -> Stdio {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.with_extension("log"))
        .map_or_else(|_| Stdio::null(), Stdio::from)
}

/// Ten documents `0`..`9` with `n` = their number, written through `_bulk` on node `at`.
fn ten_documents() -> String {
    let mut lines = Vec::new();
    for n in 0..10 {
        lines.push(json!({"index": {"_index": "logs", "_id": n.to_string()}}).to_string());
        lines.push(json!({"n": n, "tag": format!("t{}", n % 3)}).to_string());
    }
    lines.join("\n") + "\n"
}

const LOGS: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

const SEARCH: &str = r#"{"size":3,"sort":[{"n":"desc"}],
    "aggs":{"sum":{"sum":{"field":"n"}},"tags":{"terms":{"field":"tag"}}}}"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_cluster_forms_and_every_node_answers_for_all_shards() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");

    let (status, created) = cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let (status, bulk) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&ten_documents()),
        )
        .await;
    assert_eq!(
        (status, &bulk["errors"]),
        (StatusCode::OK, &json!(false)),
        "{bulk}"
    );
    let ids: Vec<&Value> = bulk["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["index"]["_id"])
        .collect();
    assert_eq!(
        ids,
        (0..10)
            .map(|n| json!(n.to_string()))
            .collect::<Vec<_>>()
            .iter()
            .collect::<Vec<_>>()
    );

    for at in 0..cluster.nodes.len() {
        assert_eq!(cluster.get(at, "/logs/_count").await["count"], 10);
        let (status, found) = cluster
            .call(at, Method::POST, "/logs/_search", Some(SEARCH))
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert_eq!(found["hits"]["total"]["value"], 10);
        assert_eq!(
            found["_shards"],
            json!({"total": 3, "successful": 3, "skipped": 0, "failed": 0})
        );
        let top: Vec<&Value> = found["hits"]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| &hit["_id"])
            .collect();
        assert_eq!(top, [&json!("9"), &json!("8"), &json!("7")]);
        assert_eq!(found["aggregations"]["sum"]["value"], 45.0);
        let buckets = &found["aggregations"]["tags"]["buckets"];
        assert_eq!(buckets[0], json!({"key": "t0", "doc_count": 4}));
        assert_eq!(cluster.get(at, "/logs/_doc/7").await["_source"]["n"], 7);
    }

    let shards = cluster.get(0, "/_cat/shards?format=json").await;
    let nodes: std::collections::BTreeSet<&str> = shards
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["node"].as_str())
        .collect();
    assert_eq!(
        nodes.into_iter().collect::<Vec<_>>(),
        ["n1", "n2", "n3"],
        "{shards}"
    );
    let health = cluster.get(coordinator, "/_cluster/health").await;
    assert_eq!(
        (
            &health["status"],
            &health["number_of_nodes"],
            &health["number_of_data_nodes"]
        ),
        (&json!("green"), &json!(4), &json!(3))
    );
    assert_eq!(
        cluster.get(coordinator, "/logs/_mapping").await["logs"]["mappings"]["properties"]["n"]["type"],
        "long"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_data_node_turns_the_cluster_red_until_it_returns_with_its_documents() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;
    cluster
        .call(
            coordinator,
            Method::POST,
            "/_bulk?refresh=true",
            Some(&ten_documents()),
        )
        .await;
    let manager = cluster.manager(coordinator).await;
    let lost = ["n1", "n2", "n3"]
        .into_iter()
        .find(|name| *name != manager)
        .unwrap();
    let lost = cluster.node(lost);

    cluster.stop(lost).await;
    let health = cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "red"
        })
        .await;
    assert_eq!(
        (&health["number_of_nodes"], &health["unassigned_shards"]),
        (&json!(3), &json!(1))
    );
    let counted = cluster.get(coordinator, "/logs/_count").await;
    assert_eq!(counted["_shards"]["failed"], 1, "{counted}");

    cluster.restart(lost);
    cluster
        .wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    for at in 0..cluster.nodes.len() {
        assert_eq!(
            cluster.get(at, "/logs/_count").await["count"],
            10,
            "on {}",
            cluster.nodes[at].name
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_manager_is_elected_and_keeps_the_metadata() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;
    let first = cluster.manager(coordinator).await;
    let first = cluster.node(&first);

    cluster.stop(first).await;
    cluster
        .wait(
            coordinator,
            "/_cat/nodes?format=json&h=name,cluster_manager",
            |nodes| {
                nodes.as_array().is_some_and(|rows| {
                    rows.iter().any(|row| {
                        row["cluster_manager"] == "*"
                            && row["name"] != cluster.nodes[first].name.as_str()
                    })
                })
            },
        )
        .await;
    let (status, created) = cluster
        .call(
            coordinator,
            Method::PUT,
            "/after",
            Some(r#"{"settings":{"number_of_shards":2,"number_of_replicas":0}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");

    cluster.restart(first);
    cluster.wait_for_nodes(coordinator, 4).await;
    let indices = cluster
        .wait(first, "/_cat/indices?format=json&h=index", |rows| {
            rows.as_array().is_some_and(|rows| rows.len() == 2)
        })
        .await;
    assert_eq!(indices, json!([{"index": "after"}, {"index": "logs"}]));
}
