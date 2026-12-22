//! The node's identity (ADR 0019): its cluster and node names, roles and attributes from the config, and the cluster
//! uuid and node id OpenSearch generates once and keeps, here in `<data_dir>/node.json`, and the cluster settings. `GET /`, `_cluster/health`,
//! `_nodes` and the `_cat` APIs render from it.

use std::{
    collections::BTreeMap,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::config::cluster;

/// The file under `data_dir` that keeps the generated ids across restarts.
const NODE_FILE: &str = "node.json";

/// What makes this node itself.
#[derive(Debug, Clone)]
pub struct Node {
    pub cluster_name: String,
    pub cluster_uuid: String,
    pub name: String,
    pub id: String,
    pub roles: Vec<String>,
    pub attributes: BTreeMap<String, String>,
    /// The HTTP address, as `_nodes` and `_cat/nodes` report it.
    pub bind: SocketAddr,
    /// `limits.max_body_bytes`, reported as `http.max_content_length_in_bytes`.
    pub max_content_length: u64,
    /// The document writes in flight (ADR 0120).
    pub pressure: Arc<crate::pressure::Pressure>,
    /// Forwarding to a central OpenSearch (ADR 0129).
    pub forwarder: Arc<crate::forward::Forwarder>,
    /// The cluster settings `PUT /_cluster/settings` keeps.
    pub settings: Arc<crate::cluster_settings::Store>,
    /// The ingest pipelines `PUT /_ingest/pipeline` keeps (ADR 0042).
    pub pipelines: Arc<edgewit_core::ingest::store::Pipelines>,
    /// `data_dir`, whose file system `_nodes/stats` reports as `fs`.
    pub data_dir: PathBuf,
    /// When this process started, in epoch milliseconds: an index created since then came from an empty store, as
    /// `_cat/recovery` reports.
    pub started: u64,
}

/// The generated part of the identity, kept in `node.json`.
#[derive(Debug, Serialize, Deserialize)]
struct Ids {
    cluster_uuid: String,
    node_id: String,
}

impl Default for Node {
    /// The identity of a node with the default config and fixed ids, for tests and tools that build the router
    /// without a data directory.
    fn default() -> Self {
        let config_node = cluster::Node::default();
        Self {
            cluster_name: cluster::Cluster::default().name,
            cluster_uuid: "edgewit-single-node".to_owned(),
            name: config_node.name,
            id: "edgewit".to_owned(),
            roles: config_node.roles,
            attributes: config_node.attr,
            bind: SocketAddr::from(([127, 0, 0, 1], 9200)),
            max_content_length: 104_857_600,
            pressure: Arc::default(),
            forwarder: Arc::default(),
            settings: Arc::default(),
            pipelines: Arc::default(),
            data_dir: PathBuf::from("."),
            started: now_millis(),
        }
    }
}

impl Node {
    /// The identity the config describes, with the ids from `data_dir/node.json`, generated and written on the first
    /// start.
    ///
    /// # Errors
    ///
    /// `node.json` cannot be read, parsed or written.
    pub fn load(config: &crate::config::Config) -> io::Result<Self> {
        let ids = ids(&config.data_dir)?;
        let searches = &config.thread_pool.search;
        crate::search::pool::node().configure(
            &config.node.name,
            searches.size,
            searches.queue_size,
        );
        Ok(Self {
            cluster_name: config.cluster.name.clone(),
            cluster_uuid: ids.cluster_uuid,
            name: config.node.name.clone(),
            id: ids.node_id,
            roles: config.node.roles.clone(),
            attributes: config.node.attr.clone(),
            bind: config.bind,
            max_content_length: config.limits.max_body_bytes,
            pressure: Arc::new(crate::pressure::Pressure::new(
                &config.indexing_pressure.memory.limit,
            )),
            forwarder: Arc::new(crate::forward::Forwarder::new(config).map_err(io::Error::other)?),
            settings: Arc::new(crate::cluster_settings::Store::load(&config.data_dir)?),
            pipelines: Arc::new(edgewit_core::ingest::store::Pipelines::new(
                &config.data_dir,
            )),
            data_dir: config.data_dir.clone(),
            started: now_millis(),
        })
    }

    /// The roles as `_cat/nodes` abbreviates them in `node.role`, sorted: `d` data, `i` ingest, `m` cluster manager,
    /// `r` remote cluster client, `s` search, `w` warm.
    #[must_use]
    pub fn role_letters(&self) -> String {
        role_letters(&self.roles)
    }

    /// The roles, sorted, with `master` named `cluster_manager` as OpenSearch 3 reports it.
    #[must_use]
    pub fn sorted_roles(&self) -> Vec<String> {
        let mut roles: Vec<String> = self
            .roles
            .iter()
            .map(|role| {
                if role == "master" {
                    "cluster_manager".to_owned()
                } else {
                    role.clone()
                }
            })
            .collect();
        roles.sort();
        roles.dedup();
        roles
    }

    /// The address clients reach this node at: the bind address, or loopback for an unspecified one.
    #[must_use]
    pub fn publish_address(&self) -> SocketAddr {
        let mut address = self.bind;
        if address.ip().is_unspecified() {
            address.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
        }
        address
    }
}

/// The ids in `dir/node.json`, generated and written durably when the file does not exist yet.
fn ids(dir: &Path) -> io::Result<Ids> {
    match std::fs::read(dir.join(NODE_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let ids = Ids {
                cluster_uuid: edgewit_core::id::generate()?,
                node_id: edgewit_core::id::generate()?,
            };
            std::fs::create_dir_all(dir)?;
            let bytes = serde_json::to_vec_pretty(&ids).map_err(io::Error::other)?;
            edgewit_core::atomic_file::write(dir, NODE_FILE, &bytes)?;
            Ok(ids)
        }
        Err(err) => Err(err),
    }
}

/// `_cat/nodes`' `node.role` letters of `roles`; `-` for a coordinating-only node, as OpenSearch shows it.
#[must_use]
pub fn role_letters(roles: &[String]) -> String {
    let mut letters: Vec<char> = roles
        .iter()
        .filter_map(|role| match role.as_str() {
            "data" => Some('d'),
            "ingest" => Some('i'),
            "cluster_manager" | "master" => Some('m'),
            "remote_cluster_client" => Some('r'),
            "search" => Some('s'),
            "warm" => Some('w'),
            _ => None,
        })
        .collect();
    if letters.is_empty() {
        return "-".to_owned();
    }
    letters.sort_unstable();
    letters.dedup();
    letters.into_iter().collect()
}

#[cfg(test)]
mod tests;

/// The time now in epoch milliseconds; zero on a clock before 1970.
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
