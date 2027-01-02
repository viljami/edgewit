//! A node of an Edgewit cluster (ADR 0022). The nodes elect a cluster manager with Raft (openraft) and replicate one
//! [`ClusterState`] through its log: the members, which of them are live, the index metadata and where each shard
//! is. Every node keeps its catalog in step with that state ([`sync`]), opens only its own shards, and can coordinate
//! any request ([`route`]): metadata changes go to the manager, document writes to their shard's node, and searches
//! fan out to every node holding a searched shard. Nodes talk over the transport ([`transport`]), HTTP/1.1 on
//! `transport.port`.

mod async_search;
pub mod background;
pub mod bulk;
pub mod ccs;
pub mod collapse;
mod copies;
pub mod copy;
mod decommission;
pub mod deferred;
pub mod discovery;
pub mod disk;
pub mod feed;
pub mod global;
pub mod held;
pub mod import;
pub mod ingest;
pub(crate) mod ingestion;
pub mod jobs;
pub mod launch;
pub mod logins;
pub mod mget;
pub mod parts;
pub mod pit;
pub mod quorum;
pub mod reach;
pub mod recovery;
pub mod replication;
pub mod report;
mod resize;
pub mod route;
pub mod running;
pub mod scale;
pub mod scroll;
pub mod search;
pub mod search_copies;
pub mod segments;
pub mod shards;
pub mod shared;
pub mod stats;
pub mod sync;
pub mod take;
pub mod tasks;
pub mod throttled;
pub mod transport;
pub mod unwell;
pub mod validate;
pub mod verify;

use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::{Arc, OnceLock, atomic::AtomicBool},
    time::Duration,
};

use edgewit_cluster::{
    ClusterState, Command, Member, Raft,
    client::Client,
    log_store::LogStore,
    network::Network,
    openraft::{self, async_runtime::WatchReceiver},
    state_machine::StateMachine,
};
use tokio::sync::{Mutex, MutexGuard, watch};

use crate::{config::Config, node::Node};

/// The header a forwarded request carries: the cluster state version its sender had applied, which the receiver
/// waits for before it handles the request, so a node never answers from an older state than the one that sent it.
pub const STATE_VERSION: &str = "x-edgewit-state-version";

/// How long a node waits for the cluster state to catch up with a forwarded request.
/// The transport path a node answers once it has applied a state version.
pub const APPLIED: &str = "/_cluster_internal/applied";

const CATCH_UP: Duration = Duration::from_secs(30);

/// This node's part in the cluster.
pub struct Cluster {
    pub raft: Raft,
    machine: StateMachine,
    pub client: Client,
    /// This node as the others know it.
    pub local: Member,
    /// `cluster.name`.
    pub name: String,
    /// `discovery.seed_hosts`, as `host:port`.
    pub seed_hosts: Vec<String>,
    /// `cluster.initial_cluster_manager_nodes`.
    pub initial_managers: Vec<String>,
    /// The cluster state version the local catalog and shards were last brought to.
    synced: watch::Sender<u64>,
    /// Held while the manager changes metadata and publishes it, so publications never overtake each other.
    metadata: Mutex<()>,
    /// When this node last heard from the cluster (ADR 0127).
    contact: reach::Contact,
    /// The nodes whose disk fails (ADR 0478), as this node heard as the manager.
    pub unwell: unwell::Reports,
    /// Whether this node does not stand for election, because its own disk fails.
    steps_back: AtomicBool,
    /// The primaries here that end where their replicas do (ADR 0194).
    pub compared: replication::resume::Compared,
    /// The peer recoveries this node took as a replica (ADR 0053).
    pub recoveries: recovery::log::Recoveries,
    /// How far this node's replicas are behind with segment replication.
    pub lags: segments::lag::Lags,
    /// The copies here that only search (ADR 0144).
    pub following: search_copies::Following,
    /// What this node knows about the nodes it asked to search (ADR 0210).
    pub adaptive: Arc<crate::adaptive::Adaptive>,
    /// The weights of weighted routing.
    pub weighted: Arc<crate::weighted::Store>,
    /// The zone that is out of service.
    pub decommission: Arc<crate::decommission::Store>,
    /// The tasks waiting for this node to apply them as the manager (ADR 0061).
    pub tasks: tasks::Tasks,
    /// What the auto-follow rules did while this node was the manager (ADR 0089).
    pub autofollow: crate::ccr::watch::Stats,
    /// What cross-cluster replication read and wrote here (ADR 0090).
    pub replication: crate::ccr::stats::Stats,
    /// The node's cluster settings, which name the remote clusters (ADR 0085).
    pub settings: Arc<crate::cluster_settings::Store>,
    /// The security layer, once it is built, which checks the users of other clusters' searches (ADR 0086).
    pub security: OnceLock<Arc<crate::security::Layer>>,
    /// `security.enabled`: until [`Cluster::security`] is set, other clusters' searches are refused.
    pub secured: bool,
    /// The open scrolls and points in time of this node (ADR 0094).
    pub contexts: Arc<crate::contexts::Contexts>,
    /// The `_reindex` and by-query tasks of this node (ADR 0041), shared by the API and the coordination of a task
    /// over the cluster (ADR 0098).
    pub running: Arc<crate::tasks::Tasks>,
}

impl std::fmt::Debug for Cluster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cluster")
            .field("name", &self.name)
            .field("local", &self.local)
            .finish_non_exhaustive()
    }
}

impl Cluster {
    /// Opens the Raft log and state under `<data_dir>/cluster/` and starts Raft. Nothing is sent before the
    /// transport and [`discovery::run`] are started.
    ///
    /// # Errors
    ///
    /// The cluster files cannot be opened, or Raft does not start.
    pub async fn start(
        config: &Config,
        node: &Node,
        transport: SocketAddr,
        tls: Option<rustls::ClientConfig>,
    ) -> io::Result<Arc<Self>> {
        let dir = config.data_dir.join("cluster");
        let log = LogStore::open(&dir.join("raft"))?;
        let machine = StateMachine::open(&dir.join("state"))?;
        let client = Client::counted(None, tls, Arc::clone(&node.traffic));
        let seed_hosts: Vec<String> = config
            .discovery
            .seed_hosts
            .iter()
            .map(|host| with_port(host, 9300))
            .collect();
        let publish = publish_host(config, &seed_hosts, transport.ip()).await;
        let local = Member {
            id: node.id.clone(),
            name: node.name.clone(),
            raft_id: edgewit_cluster::raft_id(&node.id),
            transport: format!("{publish}:{}", transport.port()),
            http: format!("{publish}:{}", node.bind.port()),
            roles: node.sorted_roles(),
            attributes: node.attributes.clone(),
            version: edgewit_core::VERSION.to_owned(),
        };
        let raft_config = openraft::Config {
            cluster_name: config.cluster.name.clone(),
            heartbeat_interval: 250,
            election_timeout_min: 1000,
            election_timeout_max: 2000,
            enable_pre_vote: Some(true),
            snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(200),
            max_in_snapshot_log_to_keep: 50,
            ..openraft::Config::default()
        }
        .validate()
        .map_err(io::Error::other)?;
        let raft = Raft::new(
            local.raft_id,
            Arc::new(raft_config),
            Network::new(client.clone()),
            log,
            machine.clone(),
        )
        .await
        .map_err(io::Error::other)?;
        let (synced, _) = watch::channel(0);
        let (tasks, batches) = tasks::Tasks::new();
        tokio::spawn(tasks::run(raft.clone(), batches));
        let contexts = Arc::new(crate::contexts::Contexts::on_node(&local.id));
        let running = Arc::new(crate::tasks::Tasks::new(&local.id));
        Ok(Arc::new(Self {
            raft,
            machine,
            client,
            local,
            name: config.cluster.name.clone(),
            seed_hosts,
            initial_managers: config.cluster.initial_cluster_manager_nodes.clone(),
            synced,
            metadata: Mutex::new(()),
            contact: reach::Contact::default(),
            unwell: unwell::Reports::default(),
            steps_back: AtomicBool::new(false),
            compared: replication::resume::Compared::default(),
            recoveries: recovery::log::Recoveries::default(),
            lags: segments::lag::Lags::default(),
            following: search_copies::Following::default(),
            tasks,
            autofollow: crate::ccr::watch::Stats::default(),
            replication: crate::ccr::stats::Stats::default(),
            adaptive: Arc::clone(&node.adaptive),
            weighted: Arc::clone(&node.weighted),
            decommission: Arc::clone(&node.decommission),
            settings: Arc::clone(&node.settings),
            security: OnceLock::new(),
            secured: config.security.enabled,
            contexts,
            running,
        }))
    }

    /// The cluster state as this node last applied it.
    #[must_use]
    pub fn state(&self) -> Arc<ClusterState> {
        self.machine.current()
    }

    /// How many states came to this node as a whole, and how many as a change, since it started.
    #[must_use]
    pub fn states_came(&self) -> (u64, u64) {
        self.machine.came()
    }

    /// How many changes of the state this node has in its log but not in its state, and how many its indices do not follow yet.
    #[must_use]
    pub fn states_waiting(&self) -> (u64, u64) {
        let metrics = self.raft.metrics();
        let metrics = metrics.borrow_watched();
        let applied = metrics.last_applied.map_or(0, |id| id.index());
        let logged = metrics.last_log_index.unwrap_or(0);
        (
            logged.saturating_sub(applied),
            applied.saturating_sub(self.synced()),
        )
    }

    /// The states as they are applied.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Arc<ClusterState>> {
        self.machine.subscribe()
    }

    /// The elected cluster manager's Raft id and transport address, when one is known.
    #[must_use]
    pub fn leader(&self) -> Option<(u64, String)> {
        let metrics = self.raft.metrics();
        let metrics = metrics.borrow_watched();
        let id = metrics.current_leader?;
        let addr = metrics.membership_config.get_node(&id)?.addr.clone();
        Some((id, addr))
    }

    /// Whether this node is the elected cluster manager.
    #[must_use]
    pub fn is_leader(&self) -> bool {
        self.leader()
            .is_some_and(|(id, _)| id == self.local.raft_id)
    }

    /// The live member that is the elected cluster manager.
    #[must_use]
    pub fn manager(&self) -> Option<Member> {
        let (id, _) = self.leader()?;
        self.state().by_raft_id(id).cloned()
    }

    /// Proposes `command` as the elected manager, through its task queue ([`tasks`]), and waits until it is
    /// committed and applied here. Returns the state version it produced.
    ///
    /// # Errors
    ///
    /// This node is not the manager, or the cluster cannot commit (no quorum).
    pub async fn propose(&self, command: Command) -> Result<u64, String> {
        tokio::time::timeout(CATCH_UP, self.tasks.propose(command))
            .await
            .map_err(|_| "the cluster did not commit the change in time".to_owned())?
    }

    /// Proposes `command` here when this node is the cluster manager, else on the manager over the transport.
    /// Returns the state version that holds it.
    ///
    /// # Errors
    ///
    /// No manager is known, it cannot be reached, or it cannot commit.
    pub async fn propose_anywhere(&self, command: Command) -> Result<u64, String> {
        if self.is_leader() {
            return self.propose(command).await;
        }
        let (_, manager) = self
            .leader()
            .ok_or_else(|| "no cluster manager is elected".to_owned())?;
        self.client
            .post_json::<_, u64>(&manager, replication::PROPOSE, &command, CATCH_UP)
            .await
            .map_err(|err| err.message)
    }

    /// Holds off other metadata changes on this node until the guard drops.
    pub async fn lock_metadata(&self) -> MutexGuard<'_, ()> {
        self.metadata.lock().await
    }

    /// Records that the local catalog and shards reflect state `version`.
    pub fn mark_synced(&self, version: u64) {
        self.synced.send_if_modified(|synced| {
            let newer = version > *synced;
            if newer {
                *synced = version;
            }
            newer
        });
    }

    /// The state version the local catalog and shards reflect.
    #[must_use]
    pub fn synced(&self) -> u64 {
        *self.synced.borrow()
    }

    /// Whether this node may serve clients: it is the manager, or it has heard from the manager since it started and
    /// has applied everything the cluster committed. A node that restarts holds the state it had when it stopped,
    /// and must not route a request by that state (to a primary that has since moved, say).
    pub(crate) fn caught_up(&self) -> bool {
        let metrics = self.raft.metrics().borrow_watched().clone();
        if metrics.state == openraft::ServerState::Leader {
            return true;
        }
        let applied = metrics.last_applied.map_or(0, |log| log.index);
        let caught_up = metrics.current_leader.is_some()
            && metrics.last_leader_contact.is_some()
            && metrics
                .cluster_committed
                .is_some_and(|committed| applied >= committed.index);
        caught_up && self.synced() >= self.state().version
    }

    /// Waits until this node may serve clients ([`Cluster::caught_up`]). Returns whether it may.
    pub async fn wait_caught_up(&self) -> bool {
        let deadline = tokio::time::Instant::now() + CATCH_UP;
        loop {
            if self.caught_up() {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits until every other live node has applied state `version`, as OpenSearch's manager waits for the nodes
    /// to acknowledge a published state; a node that does not answer in time is left behind. Whether all did.
    pub async fn wait_applied_everywhere(&self, version: u64) -> bool {
        let state = self.state();
        let waits = state
            .live_members()
            .filter(|member| member.id != self.local.id)
            .map(|member| {
                self.client
                    .post_json::<_, ()>(&member.transport, APPLIED, &version, CATCH_UP)
            });
        futures_util::future::join_all(waits)
            .await
            .iter()
            .all(Result::is_ok)
    }

    /// Waits until the local catalog and shards reflect state `version` or later. Returns whether they do.
    pub async fn wait_synced(&self, version: u64) -> bool {
        let mut synced = self.synced.subscribe();
        tokio::time::timeout(CATCH_UP, synced.wait_for(|synced| *synced >= version))
            .await
            .is_ok_and(|waited| waited.is_ok())
    }
}

/// `host` with `port` when it names none.
#[must_use]
pub fn with_port(host: &str, port: u16) -> String {
    if host.parse::<SocketAddr>().is_ok() {
        return host.to_owned();
    }
    if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv6()) {
        return format!("[{host}]:{port}");
    }
    match host.rsplit_once(':') {
        Some((_, tail)) if tail.parse::<u16>().is_ok() => host.to_owned(),
        _ => format!("{host}:{port}"),
    }
}

/// The host other nodes reach this one at: `transport.publish_host`, a specific listen address, or the address this
/// machine reaches the first seed host from.
async fn publish_host(config: &Config, seeds: &[String], listen: IpAddr) -> String {
    if let Some(host) = &config.transport.publish_host {
        return host.clone();
    }
    if !listen.is_unspecified() {
        return listen.to_string();
    }
    for seed in seeds {
        let Ok(mut addrs) = tokio::net::lookup_host(seed.as_str()).await else {
            continue;
        };
        let Some(addr) = addrs.next() else {
            continue;
        };
        let any: SocketAddr = if addr.is_ipv4() {
            ([0, 0, 0, 0], 0).into()
        } else {
            (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
        };
        // A UDP "connect" sends nothing; it only picks the route, and so the local address, to the seed.
        let route = std::net::UdpSocket::bind(any).and_then(|socket| {
            socket.connect(addr)?;
            socket.local_addr()
        });
        if let Ok(local) = route {
            return local.ip().to_string();
        }
    }
    "127.0.0.1".to_owned()
}

/// Whether `dir` holds a node that was ever part of a cluster.
#[must_use]
pub fn has_cluster_files(data_dir: &Path) -> bool {
    data_dir.join("cluster").exists()
}

#[cfg(test)]
mod tests;
