//! `cluster.*`, `node.*` and `discovery.*` (ADR 0019): OpenSearch's cluster settings under OpenSearch's names, so an
//! OpenSearch `docker-compose.yml` or Helm values file maps one to one. Edgewit is one node: discovery other than
//! `single-node` fails fast with a clear message instead of silently forming no cluster.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/discovery-gateway-settings/>

use std::collections::BTreeMap;

use serde::Deserialize;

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
    /// `cluster.initial_cluster_manager_nodes`: must stay empty until clustering exists.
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
    /// `node.roles`: a single node holds them all, so it needs `data` and `cluster_manager` at least.
    pub roles: Vec<String>,
    /// `node.attr.*`: free-form attributes, reported by `_nodes`.
    pub attr: BTreeMap<String, String>,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            name: "edgewit".to_owned(),
            roles: ["cluster_manager", "data", "ingest", "remote_cluster_client"]
                .map(str::to_owned)
                .to_vec(),
            attr: BTreeMap::new(),
        }
    }
}

/// `discovery.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Discovery {
    /// `discovery.type`: `single-node`, the only kind Edgewit runs.
    #[serde(rename = "type")]
    pub kind: String,
    /// `discovery.seed_hosts`: must stay empty until clustering exists.
    pub seed_hosts: Vec<String>,
}

impl Default for Discovery {
    fn default() -> Self {
        Self {
            kind: "single-node".to_owned(),
            seed_hosts: Vec::new(),
        }
    }
}

/// Why the cluster settings cannot run on one node: the dotted key and the reason, or `None` when they can.
pub(super) fn check(
    cluster: &Cluster,
    node: &Node,
    discovery: &Discovery,
) -> Option<(&'static str, String)> {
    const ONE_NODE: &str =
        "Edgewit runs as a single node; multi-node clusters are planned (see the clustering plan)";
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
    let has = |role: &str| node.roles.iter().any(|held| held == role);
    if !has("data") || !(has("cluster_manager") || has("master")) {
        return Some((
            "node.roles",
            format!("{ONE_NODE}, so the node must hold the [data] and [cluster_manager] roles"),
        ));
    }
    if discovery.kind != "single-node" {
        return Some((
            "discovery.type",
            format!("{ONE_NODE}: only [single-node] is supported"),
        ));
    }
    if !discovery.seed_hosts.is_empty() {
        return Some((
            "discovery.seed_hosts",
            format!("{ONE_NODE}: leave it unset"),
        ));
    }
    if !cluster.initial_cluster_manager_nodes.is_empty() {
        return Some((
            "cluster.initial_cluster_manager_nodes",
            format!("{ONE_NODE}: leave it unset"),
        ));
    }
    None
}

#[cfg(test)]
mod tests;
