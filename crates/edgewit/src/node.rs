//! The node's identity (ADR 0019): its cluster and node names, roles and attributes from the config, and the cluster
//! uuid and node id OpenSearch generates once and keeps, here in `<data_dir>/node.json`, and the cluster settings. `GET /`, `_cluster/health`,
//! `_nodes` and the `_cat` APIs render from it.

use std::{
    collections::BTreeMap,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use serde::{Deserialize, Serialize};

use edgewit_core::{engine::Engine, ingest::store::Pipelines};

use crate::{
    config::{Config, cluster},
    tls::{
        nodes::Nodes,
        renew::{Certificates, Identity},
    },
};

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
    /// `monitor.fs.health.*`, read when the node started (ADR 0478).
    pub disk_checks: crate::config::monitor::Health,
    /// The document writes in flight (ADR 0120).
    pub pressure: Arc<crate::pressure::Pressure>,
    /// The asynchronous searches that this node runs and the results it keeps (ADR 0320).
    pub async_searches: Arc<crate::async_search::AsyncSearches>,
    /// The certificates it shows, where `security.enabled` lets administrators see and renew them (ADR 0399).
    pub certificates: Option<Arc<Certificates>>,
    /// The nodes that it answers in a cluster (ADR 0474).
    pub nodes: Arc<Nodes>,
    /// The tasks of this node, once its API is built: a shutdown stops them (ADR 0396).
    pub tasks: OnceLock<Arc<crate::tasks::Tasks>>,
    /// What it says to the other nodes of a cluster and hears from them (ADR 0520).
    pub traffic: Arc<edgewit_cluster::traffic::Traffic>,
    /// The cluster that it is in, once it has started.
    pub cluster: OnceLock<std::sync::Weak<crate::cluster::Cluster>>,
    /// What this node knows about the nodes it asked to search (ADR 0210).
    pub adaptive: Arc<crate::adaptive::Adaptive>,
    /// How many searches the nodes of each zone get (ADR 0211).
    pub weighted: Arc<crate::weighted::Store>,
    /// The zone that is out of service (ADR 0212).
    pub decommission: Arc<crate::decommission::Store>,
    /// The deployments under way, and the nodes they drain.
    pub deployments: Arc<crate::deployments::Store>,
    /// The workload groups (ADR 0410) and what this node counts of them.
    pub workload: Arc<crate::workload::state::Workload>,
    /// The top searches (ADR 0412).
    pub insights: Arc<crate::insights::Insights>,
    /// Forwarding to a central OpenSearch (ADR 0129).
    pub forwarder: Arc<crate::forward::Forwarder>,
    /// Sending messages to channels (ADR 0194).
    pub notifier: Arc<crate::notifications::Notifier>,
    /// Calling models (ADR 0340).
    pub ml: Arc<crate::ml::Ml>,
    /// The workflows (ADR 0430).
    pub flows: Arc<crate::flow::Flows>,
    /// What the runs of monitors (ADR 0195) keep.
    pub alerting: Arc<crate::alerting::Alerting>,
    /// What the runs of index transforms (ADR 0321) keep.
    pub transforms: Arc<crate::transforms::Transforms>,
    /// What the anomaly detectors (ADR 0346) know.
    pub detectors: Arc<crate::detectors::Detectors>,
    /// The same of the forecasters (ADR 0511).
    pub forecasters: Arc<crate::detectors::Detectors>,
    /// Held while the schedules of experiments (ADR 0349) are read and replaced.
    pub schedules: Arc<std::sync::Mutex<()>>,
    /// How often the Search Relevance Workbench did something.
    pub relevance: Arc<crate::relevance::Counts>,
    /// What the API of the saved objects of Dashboards counts.
    pub observability: Arc<crate::observability::counts::Counts>,
    /// The uploads of maps (ADR 0440).
    pub uploads: Arc<crate::geojson::counts::Counts>,
    /// What reads the streams of indices (ADR 0490).
    pub ingestion: Arc<crate::ingestion::readers::Readers>,
    /// Wakes the job that reads the databases of datasources (ADR 0441).
    pub datasources: Arc<tokio::sync::Notify>,
    /// What asking the data sources of PPL (ADR 0513) needs.
    pub sources: Arc<crate::ql::datasources::Sources>,
    /// What trains models of vectors (ADR 0442).
    pub trainer: Arc<crate::vector_models::Trainer>,
    /// How often each API was called (ADR 0397).
    pub usage: Arc<crate::nodes::usage::Usage>,
    /// What learning to rank (ADR 0347) counts.
    pub ltr: Arc<crate::ltr::Counts>,
    /// How often processors and queries of neural search ran (ADR 0372).
    pub neural: Arc<edgewit_neural_stats::counts::Counts>,
    /// The API of the whole cluster, for the requests of the node itself. The job of the detectors owns it.
    pub api: Arc<crate::internal::Api>,
    /// The clusters `_reindex` may read from (ADR 0136).
    pub remotes: Arc<crate::reindex::remote::Remotes>,
    /// The cluster settings `PUT /_cluster/settings` keeps.
    pub settings: Arc<crate::cluster_settings::Store>,
    /// The ingest pipelines `PUT /_ingest/pipeline` keeps (ADR 0042).
    pub pipelines: Arc<Pipelines>,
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
    /// The release that last started on this `data_dir` (ADR 0134); missing when that was one before vNEXT.
    #[serde(default)]
    version: Option<String>,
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
            disk_checks: crate::config::monitor::Health::default(),
            pressure: Arc::default(),
            async_searches: Arc::default(),
            traffic: Arc::default(),
            cluster: OnceLock::new(),
            adaptive: Arc::default(),
            weighted: Arc::default(),
            decommission: Arc::default(),
            deployments: Arc::default(),
            workload: Arc::default(),
            insights: Arc::default(),
            forwarder: Arc::default(),
            notifier: Arc::default(),
            ml: Arc::default(),
            flows: Arc::default(),
            alerting: Arc::default(),
            transforms: Arc::default(),
            detectors: Arc::new(crate::detectors::Detectors::new()),
            forecasters: Arc::new(crate::detectors::Detectors::new()),
            usage: Arc::default(),
            ltr: Arc::default(),
            neural: Arc::default(),
            schedules: Arc::default(),
            relevance: Arc::default(),
            observability: Arc::default(),
            uploads: Arc::default(),
            ingestion: Arc::default(),
            datasources: Arc::default(),
            sources: Arc::default(),
            trainer: Arc::default(),
            api: Arc::default(),
            remotes: Arc::default(),
            settings: Arc::default(),
            pipelines: Arc::default(),
            data_dir: PathBuf::from("."),
            certificates: None,
            nodes: Arc::default(),
            tasks: OnceLock::new(),
            started: now_millis(),
        }
    }
}

/// The stored pipelines, with the databases of `geoip` processors where `config` says.
fn pipelines(config: &Config) -> Pipelines {
    let pipelines = Pipelines::new(&config.data_dir);
    match &config.ingest.geoip.database_path {
        Some(dir) => pipelines.with_databases(dir),
        None => pipelines,
    }
}

impl Node {
    /// Gives the node what the first of its APIs is built with.
    pub(crate) fn know(&self, tasks: &Arc<crate::tasks::Tasks>, engine: &Engine) {
        self.tasks.get_or_init(|| Arc::clone(tasks));
        let catalog = || Arc::clone(engine.catalog());
        self.insights.catalog.get_or_init(catalog);
        self.pipelines.use_scripts(engine.scripts());
        engine.search_pipelines().use_scripts(engine.scripts());
    }

    /// Notes that this node shows the certificate `identity` where `place` says.
    pub fn shows(
        &self,
        place: impl FnOnce(&Certificates) -> &OnceLock<Arc<Identity>>,
        identity: Arc<Identity>,
    ) {
        if let Some(certificates) = &self.certificates {
            let _ = place(certificates).set(identity);
        }
    }

    /// The identity the config describes, with the ids from `data_dir/node.json`, generated and written on the first
    /// start.
    ///
    /// # Errors
    ///
    /// `node.json` cannot be read, parsed or written.
    pub fn load(config: &crate::config::Config) -> io::Result<Self> {
        let ids = ids(&config.data_dir)?;
        let nodes_dn = crate::security::store::load_nodes_dn(&config.security, &config.data_dir)
            .map_err(io::Error::other)?;
        let searches = &config.thread_pool.search;
        crate::search::pool::node().configure(
            &config.node.name,
            searches.size,
            searches.queue_size,
        );
        let async_searches =
            crate::async_search::AsyncSearches::load(&config.data_dir, &ids.node_id)?;
        config.indices.requests.cache.apply();
        Ok(Self {
            async_searches: Arc::new(async_searches),
            cluster_name: config.cluster.name.clone(),
            cluster_uuid: ids.cluster_uuid,
            name: config.node.name.clone(),
            id: ids.node_id,
            roles: config.node.roles.clone(),
            attributes: config.node.attr.clone(),
            bind: config.bind,
            max_content_length: config.limits.max_body_bytes,
            disk_checks: config.monitor.fs.health.clone(),
            pressure: Arc::new(crate::pressure::Pressure::new(
                &config.indexing_pressure.memory.limit,
            )),
            traffic: Arc::default(),
            cluster: OnceLock::new(),
            adaptive: Arc::default(),
            certificates: config.security.enabled.then(Arc::default),
            nodes: Arc::new(Nodes::new(&config.security, nodes_dn)),
            tasks: OnceLock::new(),
            weighted: Arc::new(crate::weighted::Store::load(&config.data_dir)?),
            decommission: Arc::new(crate::decommission::Store::load(&config.data_dir)?),
            deployments: Arc::new(crate::deployments::Store::load(&config.data_dir)?),
            workload: Arc::new(crate::workload::state::Workload::load(&config.data_dir)?),
            insights: Arc::default(),
            forwarder: Arc::new(crate::forward::Forwarder::new(config).map_err(io::Error::other)?),
            notifier: Arc::new(
                crate::notifications::Notifier::new(&config.notifications)
                    .map_err(io::Error::other)?,
            ),
            ml: Arc::new(crate::ml::Ml::new(&config.ml).map_err(io::Error::other)?),
            flows: Arc::default(),
            alerting: Arc::default(),
            transforms: Arc::default(),
            detectors: Arc::new(crate::detectors::Detectors::new()),
            forecasters: Arc::new(crate::detectors::Detectors::new()),
            usage: Arc::default(),
            ltr: Arc::default(),
            neural: Arc::default(),
            schedules: Arc::default(),
            relevance: Arc::default(),
            observability: Arc::default(),
            uploads: Arc::default(),
            ingestion: Arc::default(),
            datasources: Arc::default(),
            sources: Arc::new(
                crate::ql::datasources::Sources::new(&config.datasources)
                    .map_err(io::Error::other)?,
            ),
            trainer: Arc::default(),
            api: Arc::default(),
            remotes: Arc::new(
                crate::reindex::remote::Remotes::new(&config.reindex).map_err(io::Error::other)?,
            ),
            settings: Arc::new(crate::cluster_settings::Store::load(&config.data_dir)?),
            pipelines: Arc::new(pipelines(config)),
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

/// Makes `dir` this release's: refuses one that a newer release wrote and records this version in `node.json`
/// (ADR 0134). To be called before anything else reads or writes `dir`.
///
/// # Errors
///
/// A newer release wrote `dir`, which is then left as it is, or `node.json` cannot be read, parsed or written.
pub fn claim(dir: &Path) -> io::Result<()> {
    ids(dir)
        .map(|_| ())
        .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", dir.display())))
}

/// The ids in `dir/node.json`, generated when the file does not exist yet. The file is written durably when it does
/// not name this version, and never encrypted, so an older release reads it (ADR 0160).
fn ids(dir: &Path) -> io::Result<Ids> {
    let mut ids = match std::fs::read(dir.join(NODE_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ids {
            cluster_uuid: edgewit_core::id::generate()?,
            node_id: edgewit_core::id::generate()?,
            version: None,
        },
        Err(err) => return Err(err),
    };
    if let Some(stored) = &ids.version {
        check_version(stored, edgewit_core::VERSION)?;
    }
    if ids.version.as_deref() != Some(edgewit_core::VERSION) {
        ids.version = Some(edgewit_core::VERSION.to_owned());
        std::fs::create_dir_all(dir)?;
        let bytes = serde_json::to_vec_pretty(&ids).map_err(io::Error::other)?;
        edgewit_core::atomic_file::write_plain(dir, NODE_FILE, &bytes)?;
    }
    Ok(ids)
}

/// Refuses data of a newer version than `current`, in OpenSearch's words (`NodeMetadata.upgradeToCurrentVersion`).
fn check_version(stored: &str, current: &str) -> io::Result<()> {
    let unknown = || io::Error::other(format!("{NODE_FILE} has an unknown version [{stored}]"));
    if parts(stored).ok_or_else(unknown)? > parts(current).ok_or_else(unknown)? {
        return Err(io::Error::other(format!(
            "cannot downgrade a node from version [{stored}] to version [{current}]"
        )));
    }
    Ok(())
}

/// `major.minor.patch` as numbers.
fn parts(version: &str) -> Option<[u64; 3]> {
    let parts: Vec<u64> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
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
