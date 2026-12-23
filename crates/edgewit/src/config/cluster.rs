//! `cluster.*`, `node.*`, `discovery.*` and `transport.*` (ADR 0019, 0022): OpenSearch's cluster settings under
//! OpenSearch's names, so an OpenSearch `docker-compose.yml` or Helm values file maps one to one. A node runs alone
//! (`discovery.type: single-node`, the default) or joins a cluster (`zen`, the default once `discovery.seed_hosts` or
//! `cluster.initial_cluster_manager_nodes` is set). Settings that cannot work fail fast with the key named.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/discovery-gateway-settings/>

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};

/// The roles OpenSearch 3.10.1 knows; `master` is the deprecated name of `cluster_manager`.
const KNOWN_ROLES: &[&str] = &[
    "cluster_manager",
    "master",
    "data",
    "ingest",
    "remote_cluster_client",
    "search",
    "warm",
];

/// `cluster.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cluster {
    /// `cluster.name`: reported by `GET /`, `_cluster/health` and the node APIs.
    pub name: String,
    /// `cluster.initial_cluster_manager_nodes`: the `node.name`s of the cluster-manager-eligible nodes that elect the
    /// first manager of a new cluster.
    pub initial_cluster_manager_nodes: Vec<String>,
}

impl Default for Cluster {
    fn default() -> Self {
        Self {
            name: "edgewit".to_owned(),
            initial_cluster_manager_nodes: Vec::new(),
        }
    }
}

/// `node.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Node {
    /// `node.name`.
    pub name: String,
    /// `node.roles`: a single node holds them all, so it needs `data` and `cluster_manager` at least; in a cluster any
    /// set, `[]` being a coordinating-only node.
    pub roles: Vec<String>,
    /// `node.attr.*`: free-form attributes, reported by `_nodes`. `node.attr.remote_store.*` say where indices are kept
    /// ([`super::remote_store`]).
    #[serde(deserialize_with = "flat")]
    pub attr: BTreeMap<String, String>,
    /// `node.search.*`.
    pub search: Search,
}

/// `node.search.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    pub cache: Cache,
}

/// `node.search.cache.*` (ADR 0143).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cache {
    /// How much of its disk a node with the `warm` role uses for the snapshots it searches: a size or a percentage. A node
    /// with no other role uses 80% by default.
    pub size: Option<String>,
}

/// Reads attributes whose names have dots, which TOML nests: `a.b = "c"` is attribute `a.b`.
fn flat<'de, D: Deserializer<'de>>(attributes: D) -> Result<BTreeMap<String, String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Attribute {
        Value(String),
        Nested(BTreeMap<String, Self>),
    }
    fn add(prefix: &str, nested: BTreeMap<String, Attribute>, all: &mut BTreeMap<String, String>) {
        for (name, attribute) in nested {
            match attribute {
                Attribute::Value(value) => _ = all.insert(format!("{prefix}{name}"), value),
                Attribute::Nested(nested) => add(&format!("{prefix}{name}."), nested, all),
            }
        }
    }
    let mut all = BTreeMap::new();
    add("", BTreeMap::deserialize(attributes)?, &mut all);
    Ok(all)
}

impl Default for Node {
    fn default() -> Self {
        Self {
            name: "edgewit".to_owned(),
            roles: ["cluster_manager", "data", "ingest", "remote_cluster_client"]
                .map(str::to_owned)
                .to_vec(),
            attr: BTreeMap::new(),
            search: Search::default(),
        }
    }
}

/// `discovery.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Discovery {
    /// `discovery.type`: `single-node` or `zen`. Unset, it is `zen` when seed hosts or initial cluster managers are
    /// set and `single-node` otherwise ([`Discovery::settle`]).
    #[serde(rename = "type")]
    pub kind: String,
    /// `discovery.seed_hosts`: `host` or `host:port` (port 9300) of nodes to find the cluster through.
    pub seed_hosts: Vec<String>,
}

impl Discovery {
    /// Sets an unset `type` as OpenSearch would for these settings.
    pub(super) fn settle(&mut self, cluster: &Cluster) {
        if self.kind.is_empty() {
            let clustered =
                !self.seed_hosts.is_empty() || !cluster.initial_cluster_manager_nodes.is_empty();
            if clustered { "zen" } else { "single-node" }.clone_into(&mut self.kind);
        }
    }

    /// Whether this node joins a cluster.
    #[must_use]
    pub fn is_cluster(&self) -> bool {
        self.kind == "zen"
    }
}

/// `transport.*`: where other nodes reach this one (ADR 0022). Unused by a single node.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Transport {
    /// `transport.port`.
    pub port: u16,
    /// `transport.host`: the address to listen on; the host of `bind` when unset.
    pub host: Option<std::net::IpAddr>,
    /// `transport.publish_host`: the host other nodes connect to; when unset, the address this machine reaches the
    /// first seed host from, or the listen address.
    pub publish_host: Option<String>,
    /// `transport.tls.*`: mutual TLS between the nodes.
    pub tls: TransportTls,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            port: 9300,
            host: None,
            publish_host: None,
            tls: TransportTls::default(),
        }
    }
}

/// `transport.tls.*` (ADR 0022): the transport speaks TLS, both ways authenticated. Each node presents its PEM
/// certificate chain (`cert_file`, with its `key_file`) and accepts only nodes whose certificates `ca_file`'s
/// authorities signed. All three or none.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TransportTls {
    pub cert_file: Option<std::path::PathBuf>,
    pub key_file: Option<std::path::PathBuf>,
    pub ca_file: Option<std::path::PathBuf>,
}

/// The files of transport TLS.
pub struct TlsFiles<'a> {
    pub cert: &'a std::path::Path,
    pub key: &'a std::path::Path,
    pub ca: &'a std::path::Path,
}

impl TransportTls {
    /// The files, when transport TLS is on.
    #[must_use]
    pub fn files(&self) -> Option<TlsFiles<'_>> {
        Some(TlsFiles {
            cert: self.cert_file.as_deref()?,
            key: self.key_file.as_deref()?,
            ca: self.ca_file.as_deref()?,
        })
    }

    /// Why the files cannot run: the dotted key of a missing one, or `None`.
    #[must_use]
    pub fn check(&self) -> Option<(&'static str, String)> {
        let set = [
            ("transport.tls.cert_file", self.cert_file.is_some()),
            ("transport.tls.key_file", self.key_file.is_some()),
            ("transport.tls.ca_file", self.ca_file.is_some()),
        ];
        if set.iter().all(|(_, on)| *on) || set.iter().all(|(_, on)| !*on) {
            return None;
        }
        set.iter().find(|(_, on)| !*on).map(|(key, _)| {
            (
                *key,
                "is needed with the other transport.tls settings".to_owned(),
            )
        })
    }
}

/// Why the cluster settings cannot run: the dotted key and the reason, or `None` when they can.
pub(super) fn check(
    cluster: &Cluster,
    node: &Node,
    discovery: &Discovery,
) -> Option<(&'static str, String)> {
    if cluster.name.is_empty() || cluster.name.contains(':') {
        return Some((
            "cluster.name",
            "must be non-empty and must not contain ':'".to_owned(),
        ));
    }
    if node.name.is_empty() {
        return Some(("node.name", "must not be empty".to_owned()));
    }
    if let Some(role) = node
        .roles
        .iter()
        .find(|role| !KNOWN_ROLES.contains(&role.as_str()))
    {
        return Some((
            "node.roles",
            format!(
                "unknown role [{role}]; known roles: {}",
                KNOWN_ROLES.join(", ")
            ),
        ));
    }
    if node.roles.len() > 1 && node.roles.iter().any(|role| role == "search") {
        let reason = "search role cannot be combined with any other role on a node";
        return Some(("node.roles", reason.to_owned()));
    }
    match discovery.kind.as_str() {
        "single-node" => check_single(cluster, node, discovery),
        "zen" => check_cluster(cluster, node, discovery),
        other => Some((
            "discovery.type",
            format!("unknown discovery type [{other}]: use [single-node] or [zen]"),
        )),
    }
}

/// The rules of a node that runs alone: it holds every shard and is its own manager.
fn check_single(
    cluster: &Cluster,
    node: &Node,
    discovery: &Discovery,
) -> Option<(&'static str, String)> {
    let has = |role: &str| node.roles.iter().any(|held| held == role);
    if !has("data") || !(has("cluster_manager") || has("master")) {
        return Some((
            "node.roles",
            "with [discovery.type] [single-node] the node must hold the [data] and [cluster_manager] roles"
                .to_owned(),
        ));
    }
    if !discovery.seed_hosts.is_empty() {
        return Some((
            "discovery.seed_hosts",
            "is not allowed when [discovery.type] is set to [single-node]".to_owned(),
        ));
    }
    if !cluster.initial_cluster_manager_nodes.is_empty() {
        return Some((
            "cluster.initial_cluster_manager_nodes",
            "is not allowed when [discovery.type] is set to [single-node]".to_owned(),
        ));
    }
    None
}

/// The rules of a node that joins a cluster: it must be able to find one, by seed hosts or by bootstrapping it.
fn check_cluster(
    cluster: &Cluster,
    node: &Node,
    discovery: &Discovery,
) -> Option<(&'static str, String)> {
    let bootstraps = cluster.initial_cluster_manager_nodes.contains(&node.name);
    if discovery.seed_hosts.is_empty() && !bootstraps {
        return Some((
            "discovery.seed_hosts",
            "must name at least one node of the cluster, unless this node is one of \
             [cluster.initial_cluster_manager_nodes]"
                .to_owned(),
        ));
    }
    if let Some(host) = discovery
        .seed_hosts
        .iter()
        .find(|host| host.is_empty() || host.contains('/'))
    {
        return Some((
            "discovery.seed_hosts",
            format!("[{host}] is not a host or host:port"),
        ));
    }
    None
}

#[cfg(test)]
mod tests;
