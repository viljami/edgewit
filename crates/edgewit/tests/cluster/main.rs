//! A cluster of real `edgewit` processes on loopback (ADR 0022): three cluster-manager-eligible data nodes and one
//! coordinating-only node, formed from seed hosts and `cluster.initial_cluster_manager_nodes`.

mod adaptive;
mod agents;
mod alerting;
mod apis;
mod as_one;
mod async_search;
mod auto_create;
mod awareness;
mod balance;
mod best_objects;
mod buckets;
mod bulk_refusals;
mod busy;
mod by_query;
mod by_query_limit;
mod ccr;
mod central;
mod cluster_metrics;
mod collapsed;
mod conditions;
mod containers;
mod conversations;
#[path = "../common/cpu.rs"]
mod cpu;
mod data_streams;
mod decommission;
mod deployments;
mod detectors;
mod disk;
mod disk_budget;
mod dynamic;
mod elections;
mod encryption;
mod failover;
mod faults;
mod filters;
mod forming;
mod forward;
mod geojson;
mod guards;
mod held;
mod hidden;
mod hybrid;
mod import;
mod inactive;
mod index_blocks;
mod index_counters;
mod ingestion;
mod ip2geo;
mod ism_actions;
mod joined;
mod learning_to_rank;
mod maintenance;
mod metrics;
mod ml;
mod ml_limits;
mod ml_uploads;
mod named_nodes;
mod narrowing;
mod neural_stats;
mod next_copy;
mod nodes;
mod notifications;
mod observability;
mod past_roles;
mod pending;
mod pipelines;
mod pressure;
mod reads;
mod recovery_limits;
mod refresh_failures;
mod remote;
mod remote_store;
mod replicas;
mod request_cache;
mod reroute;
mod resize;
mod restricted_requests;
mod resumed_primary;
mod rollups;
mod routing;
mod scripts;
mod search_options;
mod search_pipelines;
mod search_relevance;
mod search_replicas;
mod search_timeout;
mod searchable;
mod secured;
mod security_analytics;
mod segments;
mod shard_apis;
mod shared_security;
mod silent;
mod silent_store;
#[path = "../common/slow.rs"]
mod slow;
mod snapshots;
mod spread_settings;
mod sql;
mod stats;
mod stream_aliases;
mod synonyms;
mod tasks;
mod term_vectors;
mod tiers;
mod tls;
mod transforms;
mod transport;
mod unwell;
mod vector_models;
mod weighted;
mod whole_results;
mod workflows;
mod workload;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use edgewit_cluster::client::Client;
use edgewit_testkit_ports::free_port;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    process::{Child, Command},
    sync::{Mutex, MutexGuard},
};

/// How long a cluster may take to form, elect a manager, or notice a node is gone.
const SETTLE: Duration = Duration::from_secs(60);

/// How many of the last lines of each node's log a failure shows.
const LOG_LINES: usize = 15;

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
    /// Variables every node gets besides its own.
    env: Vec<(String, String)>,
    /// The `Authorization` of every call, when security is on.
    auth: Option<HeaderValue>,
    dir: TempDir,
    _serial: MutexGuard<'static, ()>,
}

/// One cluster at a time: four nodes each would leave none of them enough of the machine.
static SERIAL: Mutex<()> = Mutex::const_new(());

impl Cluster {
    /// Starts `n1`..`n3` (cluster managers and data) and `c1` (coordinating only).
    async fn start() -> Self {
        Self::start_with(|_| Vec::new()).await
    }

    /// As [`Cluster::start`], every node also getting the variables `env` gives for the cluster's directory;
    /// `{name}` in a value is the node's name.
    async fn start_with(env: impl FnOnce(&Path) -> Vec<(String, String)>) -> Self {
        Self::start_as(env, None).await
    }

    /// As [`Cluster::start_with`], every call sending `auth`.
    async fn start_as(
        env: impl FnOnce(&Path) -> Vec<(String, String)>,
        auth: Option<HeaderValue>,
    ) -> Self {
        let serial = SERIAL.lock().await;
        let dir = tempfile::tempdir().expect("create temp dir");
        let env = env(dir.path());
        // Its own cluster name, so a node of no other cluster can join it.
        let name = dir
            .path()
            .file_name()
            .map(|name| name.to_string_lossy().replace('.', ""))
            .expect("a temp dir name");
        let mut nodes: Vec<Node> = ["n1", "n2", "n3", "c1"]
            .into_iter()
            .map(|name| Node {
                name: name.to_owned(),
                http: SocketAddr::from(([127, 0, 0, 1], free_port())),
                transport: free_port(),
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
            node.child = Some(spawn(node, &seeds, &name, &env));
        }
        let cluster = Self {
            nodes,
            seeds,
            name,
            client: Client::new(None),
            env,
            auth,
            dir,
            _serial: serial,
        };
        // Each node answers from its own copy of the cluster state, which may lag behind.
        for at in 0..cluster.nodes.len() {
            cluster.wait_for_nodes(at, 4).await;
        }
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
        if let Some(auth) = &self.auth {
            headers.insert(header::AUTHORIZATION, auth.clone());
        }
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
        let text = String::from_utf8_lossy(&reply.body);
        let value = serde_json::from_str(&text).unwrap_or_else(|_| text.into());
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
                "GET {path} never settled: {answer:?}\n{}",
                self.logs_end()
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The last lines each node logged, for a failure: the logs are deleted with the cluster's directory.
    fn logs_end(&self) -> String {
        let ends = self.nodes.iter().map(|node| {
            let log = std::fs::read(node.data_dir.with_extension("log")).unwrap_or_default();
            let log = String::from_utf8_lossy(&log);
            let lines: Vec<&str> = log.lines().collect();
            let end = lines[lines.len().saturating_sub(LOG_LINES)..].join("\n");
            format!("--- {}\n{end}", node.name)
        });
        ends.collect::<Vec<_>>().join("\n")
    }

    async fn wait_for_nodes(&self, at: usize, count: u64) -> Value {
        self.wait(at, "/_cluster/health", |health| {
            health["number_of_nodes"] == count
        })
        .await
    }

    /// The name of the elected cluster manager, once node `at` knows one: on a busy machine a manager can lose its
    /// election right after the cluster formed.
    async fn manager(&self, at: usize) -> String {
        let path = "/_cat/nodes?format=json&h=name,cluster_manager";
        let name = |nodes: &Value| {
            let row = nodes
                .as_array()?
                .iter()
                .find(|row| row["cluster_manager"] == "*")?;
            row["name"].as_str().map(str::to_owned)
        };
        let nodes = self.wait(at, path, |nodes| name(nodes).is_some()).await;
        name(&nodes).expect("an elected cluster manager")
    }

    async fn stop(&mut self, at: usize) {
        let mut child = self.nodes[at].child.take().expect("a running node");
        child.kill().await.expect("kill the node");
    }

    /// Starts data node `name`, which joins the running cluster through its seeds; its index.
    fn add_data_node(&mut self, name: &str) -> usize {
        self.add_node(name, "data")
    }

    /// [`Cluster::add_data_node`] with other `roles`.
    fn add_node(&mut self, name: &str, roles: &'static str) -> usize {
        let node = Node {
            name: name.to_owned(),
            http: SocketAddr::from(([127, 0, 0, 1], free_port())),
            transport: free_port(),
            data_dir: self.dir.path().join(name),
            roles,
            child: None,
        };
        let child = spawn(&node, &self.seeds, &self.name, &self.env);
        self.nodes.push(Node {
            child: Some(child),
            ..node
        });
        self.nodes.len() - 1
    }

    fn restart(&mut self, at: usize) {
        let child = spawn(&self.nodes[at], &self.seeds, &self.name, &self.env);
        self.nodes[at].child = Some(child);
    }
}

/// Starts the binary for `node`, configured by the OpenSearch image's variables, security off as these tests run
/// without users or mutual TLS.
fn spawn(node: &Node, seeds: &str, cluster: &str, env: &[(String, String)]) -> Child {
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
        .env("DISABLE_SECURITY_PLUGIN", "true")
        .envs(
            env.iter()
                .map(|(name, value)| (name, value.replace("{name}", &node.name))),
        )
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

/// `logs` with a replica of each shard that waits ten minutes for a node that left (ADR 0051).
const WAITING: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1,
    "unassigned":{"node_left":{"delayed_timeout":"10m"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

/// `logs` with a replica of each shard, copied to another node as soon as its node leaves.
const REPLICATED: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1,
    "unassigned":{"node_left":{"delayed_timeout":"0"}}},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

impl Cluster {
    /// Creates `logs` from `body` on the coordinating node, writes [`ten_documents`] and waits until it is green.
    async fn logs(&self, body: &str) -> usize {
        let coordinator = self.node("c1");
        let (status, created) = self
            .call(coordinator, Method::PUT, "/logs", Some(body))
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let (status, bulk) = self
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
        self.wait(coordinator, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
        coordinator
    }

    /// A data node other than the elected manager.
    async fn follower(&self) -> usize {
        let manager = self.manager(self.node("c1")).await;
        let name = ["n1", "n2", "n3"]
            .into_iter()
            .find(|name| *name != manager)
            .expect("a data node besides the manager");
        self.node(name)
    }
}
