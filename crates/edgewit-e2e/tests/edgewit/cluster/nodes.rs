//! Three nodes in containers on data volumes of their own, security and transport TLS on, each of which can be replaced
//! by a node of another image on the same data, killed, or cut off from the others. The nodes talk to each other on one
//! network and to clients on another, so a node cut off from the cluster still answers its clients.

use std::{
    os::unix::fs::PermissionsExt,
    process::Command,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use rcgen::{BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair};
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::faults::Faults;
use crate::container::Container;

pub const NAMES: [&str; 3] = ["n1", "n2", "n3"];

/// Obviously fake.
pub const ADMIN: (&str, &str) = ("admin", "changeme-Correct-Horse-7");

/// How long a cluster may take to form, or to be green again after a node was replaced.
const SETTLE: Duration = Duration::from_mins(2);

fn docker(args: &[&str]) {
    let output = Command::new("docker")
        .args(args)
        .output()
        .expect("run docker");
    assert!(
        output.status.success(),
        "docker {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// One cluster at a time, however many tests run at once: each keeps several cores busy.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The networks and the volumes, removed once the containers are gone.
struct Resources {
    prefix: String,
}

impl Resources {
    fn volume(&self, name: &str) -> String {
        format!("{}-{name}", self.prefix)
    }

    /// The networks: between the nodes, and to their clients.
    fn networks(&self) -> [String; 2] {
        ["nodes", "clients"].map(|name| format!("{}-{name}", self.prefix))
    }
}

impl Drop for Resources {
    fn drop(&mut self) {
        for name in NAMES.into_iter().chain(["backups"]) {
            let _ = Command::new("docker")
                .args(["volume", "rm", "-f", &self.volume(name)])
                .output();
        }
        for network in self.networks() {
            let _ = Command::new("docker")
                .args(["network", "rm", &network])
                .output();
        }
    }
}

/// How a request goes to the nodes that are up: their URLs change when a node is replaced.
#[derive(Clone)]
pub struct Api {
    client: Client,
    bases: Arc<RwLock<Vec<Option<String>>>>,
}

fn client(timeout: Duration) -> Client {
    Client::builder().timeout(timeout).build().unwrap()
}

impl Api {
    /// The same nodes, waiting up to `timeout` for each answer.
    pub fn waiting(&self, timeout: Duration) -> Self {
        Self {
            client: client(timeout),
            bases: Arc::clone(&self.bases),
        }
    }

    /// One request to node `at` as `user`: the status and the JSON answer (`null` when there is none), or why the
    /// node did not answer, which is also what a node that is down gives.
    pub async fn send_as(
        &self,
        (user, password): (&str, &str),
        at: usize,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value), String> {
        let mut request = self
            .request(at, method, path)?
            .basic_auth(user, Some(password));
        if let Some(body) = body {
            request = request.json(body);
        }
        Self::answer(request).await
    }

    /// `POST path` with NDJSON `lines`.
    pub async fn send_lines(
        &self,
        at: usize,
        path: &str,
        lines: String,
    ) -> Result<(StatusCode, Value), String> {
        let request = self
            .request(at, Method::POST, path)?
            .basic_auth(ADMIN.0, Some(ADMIN.1))
            .header("content-type", "application/x-ndjson")
            .body(lines);
        Self::answer(request).await
    }

    fn request(&self, at: usize, method: Method, path: &str) -> Result<RequestBuilder, String> {
        let base = self.bases.read().unwrap()[at % NAMES.len()]
            .clone()
            .ok_or("the node is down")?;
        Ok(self.client.request(method, format!("{base}{path}")))
    }

    async fn answer(request: RequestBuilder) -> Result<(StatusCode, Value), String> {
        let response = request.send().await.map_err(|err| err.to_string())?;
        let status = response.status();
        let answer = response.bytes().await.map_err(|err| err.to_string())?;
        Ok((
            status,
            serde_json::from_slice(&answer).unwrap_or(Value::Null),
        ))
    }

    pub async fn send(
        &self,
        at: usize,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value), String> {
        self.send_as(ADMIN, at, method, path, body).await
    }

    /// A request that must succeed on node `at`, and its answer.
    pub async fn ok(&self, at: usize, method: Method, path: &str, body: Option<&Value>) -> Value {
        let (status, answer) = self
            .send(at, method.clone(), path, body)
            .await
            .unwrap_or_else(|err| panic!("{method} {path} on {}: {err}", NAMES[at]));
        assert!(
            status.is_success(),
            "{method} {path} on {}: {status} {answer}",
            NAMES[at]
        );
        answer
    }
}

pub struct Cluster {
    pub api: Api,
    nodes: Vec<Option<Container>>,
    certificates: TempDir,
    faults: Option<Faults>,
    /// The most memory each node may use, as Docker takes it.
    memory: Option<&'static str>,
    resources: Resources,
    _serial: tokio::sync::MutexGuard<'static, ()>,
}

impl Cluster {
    /// Three nodes of `image`, once the cluster they form is green.
    pub async fn start(image: &str) -> Self {
        Self::start_with(image, None).await
    }

    /// As [`Cluster::start`], each node with at most `memory`.
    pub async fn start_within(image: &str, memory: &'static str) -> Self {
        Self::start_as(image, None, Some(memory)).await
    }

    /// As [`Cluster::start`], each node with `faults` under it.
    pub async fn start_with(image: &str, faults: Option<Faults>) -> Self {
        Self::start_as(image, faults, None).await
    }

    async fn start_as(image: &str, faults: Option<Faults>, memory: Option<&'static str>) -> Self {
        let serial = SERIAL.lock().await;
        let certificates = certificates();
        let id = certificates
            .path()
            .file_name()
            .map(|name| name.to_string_lossy().replace('.', "").to_lowercase())
            .expect("a temp dir name");
        let resources = Resources {
            prefix: format!("edgewit-cluster-{id}"),
        };
        for network in resources.networks() {
            docker(&["network", "create", &network]);
        }
        let backups = format!("{}:/backups", resources.volume("backups"));
        docker(&[
            "run",
            "--rm",
            "-v",
            &backups,
            "--entrypoint",
            "chown",
            image,
            "edgewit:edgewit",
            "/backups",
        ]);
        let mut cluster = Self {
            api: Api {
                client: client(Duration::from_secs(10)),
                bases: Arc::new(RwLock::new(vec![None; NAMES.len()])),
            },
            nodes: NAMES.iter().map(|_| None).collect(),
            certificates,
            faults,
            memory,
            resources,
            _serial: serial,
        };
        for at in 0..NAMES.len() {
            cluster.run(at, image).await;
        }
        for at in 0..NAMES.len() {
            cluster.answers(at).await;
        }
        cluster.wait_until_green().await;
        // The machine the tests run on may be short of disk, which is not what they are about.
        let settings =
            json!({"persistent": {"cluster.routing.allocation.disk.threshold_enabled": false}});
        let path = "/_cluster/settings";
        cluster.api.ok(0, Method::PUT, path, Some(&settings)).await;
        cluster
    }

    /// Stops node `at` (`kill -9` when `kill`) and starts `image` in its place, on the same data.
    pub async fn replace(&mut self, at: usize, image: &str, kill: bool) {
        self.api.bases.write().unwrap()[at] = None;
        let node = self.nodes[at].take().expect("a running node");
        if kill {
            node.docker("kill", &["--signal", "KILL"]).await;
        } else {
            node.docker("stop", &["--time", "30"]).await;
        }
        drop(node);
        self.run(at, image).await;
        self.answers(at).await;
    }

    /// `kill -9`, then the same node again.
    pub async fn crash(&self, at: usize) {
        self.api.bases.write().unwrap()[at] = None;
        self.node(at).docker("kill", &["--signal", "KILL"]).await;
        self.node(at).docker("start", &[]).await;
        self.answers(at).await;
    }

    /// Cuts node `at` off from the other nodes, not from its clients.
    pub async fn isolate(&self, at: usize) {
        let [network, _] = self.resources.networks();
        self.node(at)
            .docker("network", &["disconnect", &network])
            .await;
        self.answers(at).await;
    }

    /// Ends what [`Cluster::isolate`] did.
    pub async fn reconnect(&self, at: usize) {
        let [network, _] = self.resources.networks();
        let connect = ["connect", "--alias", NAMES[at], &network];
        self.node(at).docker("network", &connect).await;
        self.answers(at).await;
    }

    /// The faults given to [`Cluster::start_with`].
    pub fn faults(&self) -> &Faults {
        self.faults.as_ref().expect("a cluster with faults")
    }

    /// The elected cluster manager, as node `at` sees it.
    pub async fn manager(&self, at: usize) -> usize {
        self.manager_seen_by(at)
            .await
            .expect("an elected cluster manager")
    }

    async fn manager_seen_by(&self, at: usize) -> Option<usize> {
        let path = "/_cat/nodes?format=json&h=name,cluster_manager";
        let (_, rows) = self.api.send(at, Method::GET, path, None).await.ok()?;
        let elected = rows
            .as_array()?
            .iter()
            .find(|row| row["cluster_manager"] == "*")?;
        NAMES.iter().position(|name| elected["name"] == *name)
    }

    fn node(&self, at: usize) -> &Container {
        self.nodes[at].as_ref().expect("a running node")
    }

    async fn run(&mut self, at: usize, image: &str) {
        let name = NAMES[at];
        let data = format!("{}:/data", self.resources.volume(name));
        let backups = format!("{}:/backups", self.resources.volume("backups"));
        let certificates = format!("{}:/certs:ro", self.certificates.path().display());
        let all = NAMES.join(",");
        let variables = [
            "cluster.name=upgraded".to_owned(),
            format!("node.name={name}"),
            format!("transport.publish_host={name}"),
            format!("discovery.seed_hosts={all}"),
            format!("cluster.initial_cluster_manager_nodes={all}"),
            "path.repo=/backups".to_owned(),
            format!("OPENSEARCH_INITIAL_ADMIN_PASSWORD={}", ADMIN.1),
            "EDGEWIT_TRANSPORT__TLS__CERT_FILE=/certs/node.pem".to_owned(),
            "EDGEWIT_TRANSPORT__TLS__KEY_FILE=/certs/node-key.pem".to_owned(),
            "EDGEWIT_TRANSPORT__TLS__CA_FILE=/certs/ca.pem".to_owned(),
        ];
        let [network, clients] = self.resources.networks();
        let network = format!("name={network},alias={name}");
        let faults = self.faults.as_ref().map(|faults| faults.docker_args(at));
        let mut args = vec!["--network", &network, "--network", &clients];
        args.extend(faults.iter().flatten().map(String::as_str));
        args.extend(["-p", "127.0.0.1::9200"]);
        if let Some(memory) = self.memory {
            // No swap, so that a node past its memory is killed.
            args.extend(["--memory", memory, "--memory-swap", memory]);
        }
        for mount in [&data, &backups, &certificates] {
            args.extend(["-v", mount]);
        }
        for variable in &variables {
            args.extend(["-e", variable]);
        }
        self.nodes[at] = Some(Container::of(image, &args, &[]).await);
    }

    /// Waits until node `at` answers, and lets requests go to it.
    async fn answers(&self, at: usize) {
        let node = self.node(at);
        node.wait_for_root(9200).await;
        let base = format!("http://127.0.0.1:{}", node.host_port(9200).await);
        self.api.bases.write().unwrap()[at] = Some(base);
    }

    /// Waits until every node sees three nodes, the same cluster manager, and every copy of every shard in sync. A node
    /// that was cut off sees the cluster as it was until it has met the manager the others elected.
    pub async fn wait_until_green(&self) {
        let started = Instant::now();
        loop {
            let mut seen = Vec::new();
            for at in 0..NAMES.len() {
                let path = "/_cluster/health";
                let health = self.api.send(at, Method::GET, path, None).await;
                let green = health.as_ref().is_ok_and(|(_, health)| {
                    health["status"] == "green" && health["number_of_nodes"] == NAMES.len()
                });
                seen.push((green, self.manager_seen_by(at).await, health));
            }
            let elected = seen[0].1;
            if elected.is_some() && seen.iter().all(|(green, by, _)| *green && *by == elected) {
                return;
            }
            assert!(
                started.elapsed() < SETTLE,
                "no green cluster of three after {SETTLE:?}: {seen:?}\n{}",
                self.logs().await
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The last lines each node logged.
    pub async fn logs(&self) -> String {
        let mut all = String::new();
        for (name, node) in NAMES.iter().zip(&self.nodes) {
            let Some(node) = node else { continue };
            let logs = node.logs().await;
            let lines: Vec<&str> = logs.lines().collect();
            let last = lines[lines.len().saturating_sub(40)..].join("\n");
            all = format!("{all}--- {name}\n{last}\n");
        }
        all
    }
}

/// A test authority and one certificate that names every node, readable by the user the image runs as.
fn certificates() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let node_key = KeyPair::generate().unwrap();
    let mut node = CertificateParams::new(NAMES.map(str::to_owned)).unwrap();
    node.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    let node_cert = node.signed_by(&node_key, &issuer).unwrap();
    for (file, pem) in [
        ("node.pem", node_cert.pem()),
        ("node-key.pem", node_key.serialize_pem()),
        ("ca.pem", ca_cert.pem()),
    ] {
        let path = dir.path().join(file);
        std::fs::write(&path, pem).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).unwrap();
    }
    std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o755)).unwrap();
    dir
}
