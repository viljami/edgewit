//! The cluster state (ADR 0022): the members, which of them are live, the index metadata the cluster manager
//! publishes, and where each shard lives. Every node holds the same state, built by applying the same [`Command`]s in
//! log order, so [`ClusterState::apply`] must be deterministic: it reads nothing but the state and the command.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub use self::copies::{Copies, CopyOf, Kind, Listed, Move, ShardState};
use self::enable::Copy;

/// The version (major, minor) of this build.
fn own_version() -> (u64, u64) {
    let part = |text: &str| text.parse().unwrap_or(0);
    (
        part(env!("CARGO_PKG_VERSION_MAJOR")),
        part(env!("CARGO_PKG_VERSION_MINOR")),
    )
}

/// A node of the cluster, as it introduced itself when it joined.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// The node id kept in `node.json`.
    pub id: String,
    /// `node.name`.
    pub name: String,
    /// Its Raft node id, [`crate::raft_id`] of `id`.
    pub raft_id: u64,
    /// `host:port` other nodes reach its transport at.
    pub transport: String,
    /// `host:port` clients reach its HTTP API at.
    pub http: String,
    /// `node.roles`.
    pub roles: Vec<String>,
    /// `node.attr.*`.
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
    /// The Edgewit version it runs.
    #[serde(default)]
    pub version: String,
}

impl Member {
    fn has(&self, role: &str) -> bool {
        self.roles.iter().any(|held| held == role)
    }

    /// Whether it holds shards: its own, those of indices searched from a snapshot ([`searchable`]), or copies that only
    /// search ([`search`]).
    #[must_use]
    pub fn is_data(&self) -> bool {
        self.has("data") || self.is_warm() || self.is_search()
    }

    /// Whether it may hold shards of indices searched from a snapshot.
    #[must_use]
    pub fn is_warm(&self) -> bool {
        self.has("warm")
    }

    /// The host other nodes reach it at.
    #[must_use]
    pub fn host(&self) -> &str {
        let host = self.transport.rsplit_once(':');
        host.map_or(self.transport.as_str(), |(host, _)| host)
    }

    /// Whether it may be elected cluster manager, and so votes.
    #[must_use]
    pub fn is_manager(&self) -> bool {
        self.has("cluster_manager") || self.has("master")
    }
}

/// An index as allocation sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexShards {
    pub name: String,
    pub shards: u32,
    pub replicas: u32,
    /// `index.unassigned.node_left.delayed_timeout` in milliseconds: how long a replica stays allocated to a node
    /// that left before it is copied to another node (ADR 0051).
    #[serde(default = "default_delayed_ms")]
    pub delayed_ms: u64,
    /// The index's allocation filters, `index.routing.allocation.{require,include,exclude}.*` (ADR 0057).
    #[serde(default, skip_serializing_if = "filter::Filters::is_empty")]
    pub filters: filter::Filters,
    /// `index.routing.allocation.total_shards_per_node` (ADR 0141).
    #[serde(default, skip_serializing_if = "limit::PerNode::is_default")]
    pub per_node: limit::PerNode,
    /// `index.routing.{allocation,rebalance}.enable` (ADR 0308), which come before the cluster's.
    #[serde(default, skip_serializing_if = "enable::OfIndex::is_unset")]
    pub enable: enable::OfIndex,
    /// Whether it is searched from a snapshot (ADR 0143): its data is in a repository, not on its nodes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub searchable: bool,
    /// The copies that only search (ADR 0144).
    #[serde(default, skip_serializing_if = "search::Wanted::is_none")]
    pub search: search::Wanted,
}

/// OpenSearch's default `delayed_timeout`, one minute.
const fn default_delayed_ms() -> u64 {
    60_000
}

/// The metadata the cluster manager publishes: the files that hold it on every node, by file name, and the indices
/// they define, by uuid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub files: BTreeMap<String, String>,
    pub indices: BTreeMap<String, IndexShards>,
    /// The disk watermarks the cluster settings set (ADR 0054).
    #[serde(default)]
    pub disk: disk::Thresholds,
    /// The cluster's allocation filters, `cluster.routing.allocation.{require,include,exclude}.*` (ADR 0057).
    #[serde(default, skip_serializing_if = "filter::Filters::is_empty")]
    pub filters: filter::Filters,
    /// The cluster's allocation awareness, `cluster.routing.allocation.awareness.*` (ADR 0058).
    #[serde(default, skip_serializing_if = "awareness::Awareness::is_empty")]
    pub awareness: awareness::Awareness,
    /// Which copies the cluster settings allow to be allocated and rebalanced (ADR 0133).
    #[serde(default, skip_serializing_if = "enable::Enable::is_default")]
    pub enable: enable::Enable,
    /// `cluster.routing.allocation.total_shards_per_node` (ADR 0141).
    #[serde(default, skip_serializing_if = "limit::PerNode::is_default")]
    pub per_node: limit::PerNode,
    /// How the copies are spread over the nodes (ADR 0458).
    #[serde(default, skip_serializing_if = "balancing::Balancing::is_default")]
    pub balancing: balancing::Balancing,
    /// How many copies may be on their way at once.
    #[serde(default, skip_serializing_if = "copying::Limits::is_default")]
    pub copying: copying::Limits,
    /// The nodes that deployments drain (ADR 0405).
    #[serde(default, skip_serializing_if = "drain::Drains::is_empty")]
    pub drains: drain::Drains,
    /// The transient cluster settings (ADR 0133): the persistent ones are in a file.
    #[serde(default, skip_serializing_if = "transient::Transient::is_unpublished")]
    pub transient: transient::Transient,
}

/// What changes the state. Only the elected cluster manager proposes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// The first entry of a new cluster: its uuid.
    Bootstrap { cluster_uuid: String },
    /// A node joins, or joins again with new addresses or roles. It is live from now on.
    Join(Member),
    /// The nodes the manager hears from, by node id. Proposed by managers before ADR 0051; kept so their log entries
    /// still apply, as [`Command::LiveAt`] at the state's clock.
    Live(BTreeSet<String>),
    /// The nodes the manager hears from, by node id, and the manager's clock in milliseconds since the Unix epoch
    /// (ADR 0051): a node that drops out left at `at`.
    LiveAt { live: BTreeSet<String>, at: u64 },
    /// The manager's clock in milliseconds since the Unix epoch: a node that left earlier may have been away too long
    /// for its replicas to wait for it (ADR 0051).
    Tick(u64),
    /// New metadata.
    Metadata(Metadata),
    /// What changed in the metadata (ADR 0062).
    MetadataDiff(diff::MetadataDiff),
    /// A replica on `node` holds every write of the shard's primary in `term`: it may take over.
    InSync(CopyOf),
    /// A replica on `node` missed a write of the shard's primary in `term`: it must be copied again.
    Stale(CopyOf),
    /// How full each data node's disk is, by node id, as the manager last measured (ADR 0054).
    Disk(BTreeMap<String, disk::DiskUsage>),
    /// A node leaves the cluster for good, by node id: it is no longer a member nor a voter.
    Remove(String),
    /// The nodes kept out of the voting configuration, by node id (OpenSearch's voting configuration exclusions).
    Exclude(BTreeSet<String>),
    /// `_cluster/reroute` commands (ADR 0060), run in order; one that may no longer run is skipped.
    Reroute(Vec<reroute::Reroute>),
    /// Primaries start again from their repositories (ADR 0142).
    Restore(restore::Restore),
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bootstrap { cluster_uuid } => write!(f, "bootstrap {cluster_uuid}"),
            Self::Join(member) => write!(f, "join {} ({})", member.name, member.id),
            Self::Live(live) | Self::LiveAt { live, .. } => write!(f, "live {}", live.len()),
            Self::Tick(at) => write!(f, "tick {at}"),
            Self::Metadata(metadata) => write!(f, "metadata, {} indices", metadata.indices.len()),
            Self::MetadataDiff(diff) => write!(
                f,
                "metadata diff, {} files and {} indices",
                diff.files.len(),
                diff.indices.len()
            ),
            Self::InSync(copy) => write!(
                f,
                "in sync [{}][{}] on {}",
                copy.uuid, copy.shard, copy.node
            ),
            Self::Stale(copy) => {
                write!(f, "stale [{}][{}] on {}", copy.uuid, copy.shard, copy.node)
            }
            Self::Disk(disks) => write!(f, "disk usage of {} nodes", disks.len()),
            Self::Remove(node) => write!(f, "remove {node}"),
            Self::Exclude(nodes) => write!(f, "exclude {} from voting", nodes.len()),
            Self::Reroute(commands) => write!(f, "reroute, {} commands", commands.len()),
            Self::Restore(restore) => write!(f, "restore {} indices", restore.indices.len()),
        }
    }
}

/// The state every node holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterState {
    pub cluster_uuid: String,
    /// The log index of the last command applied; 0 before any.
    pub version: u64,
    /// Every node that joined and was not removed, by node id.
    pub members: BTreeMap<String, Member>,
    /// The members the manager last heard from.
    pub live: BTreeSet<String>,
    pub metadata: Metadata,
    /// The copies of each shard, by index uuid and shard number ([`allocation`]).
    pub allocation: BTreeMap<String, Vec<Copies>>,
    /// The members kept out of the voting configuration, by node id.
    #[serde(default)]
    pub voting_exclusions: BTreeSet<String>,
    /// The manager's clock at the last [`Command::LiveAt`] or [`Command::Tick`], in milliseconds since the Unix
    /// epoch; it never goes back.
    #[serde(default)]
    pub clock: u64,
    /// The members that are not live, by node id, and the clock when each left (ADR 0051).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left: BTreeMap<String, u64>,
    /// How full each data node's disk is, by node id (ADR 0054).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub disk: BTreeMap<String, disk::DiskUsage>,
}

impl ClusterState {
    /// Applies `command`, the log entry at `version`.
    pub fn apply(&mut self, command: &Command, version: u64) {
        match command {
            Command::Bootstrap { cluster_uuid } => {
                if self.cluster_uuid.is_empty() {
                    self.cluster_uuid.clone_from(cluster_uuid);
                }
            }
            Command::Join(member) => {
                self.members.insert(member.id.clone(), member.clone());
                self.live.insert(member.id.clone());
                self.left.remove(&member.id);
            }
            Command::Live(live) => self.set_live(live, self.clock),
            Command::LiveAt { live, at } => self.set_live(live, *at),
            Command::Tick(at) => self.clock = self.clock.max(*at),
            Command::Metadata(metadata) => self.metadata = metadata.clone(),
            Command::MetadataDiff(diff) => diff.apply(&mut self.metadata),
            Command::InSync(copy) => {
                if !self.start_search(copy)
                    && let Some(copies) = self.copies_mut(copy)
                    && copies.replicas.contains(&copy.node)
                {
                    copies.in_sync.insert(copy.node.clone());
                }
            }
            Command::Stale(copy) => {
                if let Some(copies) = self.copies_mut(copy) {
                    copies.in_sync.remove(&copy.node);
                }
            }
            Command::Remove(node) => {
                self.members.remove(node);
                self.live.remove(node);
                self.left.remove(node);
                self.voting_exclusions.remove(node);
                self.disk.remove(node);
            }
            Command::Exclude(nodes) => self.voting_exclusions.clone_from(nodes),
            Command::Disk(disks) => self.disk.clone_from(disks),
            Command::Reroute(commands) => {
                if let Ok((allocation, _)) = reroute::run(self, commands, true) {
                    self.allocation = allocation;
                }
            }
            Command::Restore(restore) => self.restore(restore),
        }
        self.version = version;
        allocation::allocate(self);
    }

    /// Whether every member runs `version` (major, minor) or later. Allocation that changes between versions waits
    /// for it, so every node, whatever it runs, applies the same command the same way.
    #[must_use]
    pub fn all_run(&self, version: (u64, u64)) -> bool {
        self.members.values().all(|member| {
            let mut parts = member
                .version
                .split('.')
                .map(|part| part.parse::<u64>().unwrap_or(0));
            (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= version
        })
    }

    /// Whether every member has what version `since` (major, minor) added, counting a member that runs this very build
    /// when the build is a development one from before `since` was released.
    #[must_use]
    pub fn all_have(&self, since: (u64, u64)) -> bool {
        self.all_run(since.min(own_version()))
    }

    /// Which copies may be allocated and rebalanced: every copy until all members apply the settings (ADR 0133).
    #[must_use]
    pub fn enable(&self) -> enable::Enable {
        if self.all_have(enable::SINCE) {
            self.metadata.enable
        } else {
            enable::Enable::default()
        }
    }

    /// [`Self::enable`] for the copies of index `uuid`, whose own settings come first (ADR 0308).
    #[must_use]
    pub fn enable_of(&self, uuid: &str) -> enable::Enable {
        self.enables().of(uuid)
    }

    /// [`Self::enable_of`] for many indices: the versions of the members are read once.
    #[must_use]
    pub fn enables(&self) -> enable::Enables<'_> {
        enable::Enables {
            cluster: self.enable(),
            indices: self
                .all_have(enable::SINCE_OF_INDEX)
                .then_some(&self.metadata.indices),
        }
    }

    /// Makes `live` the live members at clock `at`: a member that drops out left then, one that is back has not left.
    fn set_live(&mut self, live: &BTreeSet<String>, at: u64) {
        self.clock = self.clock.max(at);
        let live: BTreeSet<String> = live
            .iter()
            .filter(|id| self.members.contains_key(*id))
            .cloned()
            .collect();
        for gone in self.live.difference(&live) {
            self.left.insert(gone.clone(), self.clock);
        }
        self.left.retain(|id, _| !live.contains(id));
        self.live = live;
    }

    /// Whether a copy of index `uuid` on member `node`, which is not live, is still waited for: it left less than the
    /// index's `delayed_timeout` ago (ADR 0051), or no other node may get a replica now (ADR 0133).
    #[must_use]
    pub fn waits_for(&self, uuid: &str, node: &str) -> bool {
        let delay = self
            .metadata
            .indices
            .get(uuid)
            .map_or_else(default_delayed_ms, |index| index.delayed_ms);
        self.members.contains_key(node)
            && self.left.get(node).is_some_and(|at| {
                self.clock < at.saturating_add(delay)
                    || !self.enable_of(uuid).allocates(Copy::Replica)
            })
    }

    /// The earliest clock at which a copy now waited for stops being waited for; the manager proposes a
    /// [`Command::Tick`] then.
    #[must_use]
    pub fn next_expiry(&self) -> Option<u64> {
        self.allocation
            .iter()
            .flat_map(|(uuid, shards)| shards.iter().map(move |copies| (uuid, copies)))
            .flat_map(|(uuid, copies)| copies.replicas.iter().map(move |node| (uuid, node)))
            .filter(|(uuid, node)| self.waits_for(uuid, node))
            .filter_map(|(uuid, node)| {
                let delay = self.metadata.indices.get(uuid)?.delayed_ms;
                Some(self.left.get(node)?.saturating_add(delay))
            })
            .filter(|expiry| *expiry > self.clock)
            .min()
    }

    /// The copies `copy` names, when its term is the shard's.
    fn copies_mut(&mut self, copy: &CopyOf) -> Option<&mut Copies> {
        self.allocation
            .get_mut(&copy.uuid)?
            .get_mut(usize::try_from(copy.shard).ok()?)
            .filter(|copies| copies.term == copy.term)
    }

    /// The copies of shard `shard` of index `uuid`.
    #[must_use]
    pub fn copies(&self, uuid: &str, shard: u32) -> Option<&Copies> {
        self.allocation.get(uuid)?.get(usize::try_from(shard).ok()?)
    }

    /// The node the primary of shard `shard` of index `uuid` is allocated to, live or not.
    #[must_use]
    pub fn allocated(&self, uuid: &str, shard: u32) -> Option<&Member> {
        self.members
            .get(self.copies(uuid, shard)?.primary.as_ref()?)
    }

    /// Where the primary of shard `shard` of index `uuid` is.
    #[must_use]
    pub fn shard(&self, uuid: &str, shard: u32) -> ShardState<'_> {
        match self.allocated(uuid, shard) {
            Some(member) if self.live.contains(&member.id) => ShardState::Started(member),
            _ => ShardState::Unassigned,
        }
    }

    /// The replicas of shard `shard` of index `uuid` that are allocated: started or initializing, or unassigned while
    /// their node is away and waited for (ADR 0051).
    #[must_use]
    pub fn replicas(&self, uuid: &str, shard: u32) -> Vec<ShardState<'_>> {
        let Some(copies) = self.copies(uuid, shard) else {
            return Vec::new();
        };
        copies
            .replicas
            .iter()
            .filter_map(|node| self.members.get(node))
            .map(|member| {
                if !self.live.contains(&member.id) {
                    ShardState::Unassigned
                } else if copies.in_sync.contains(&member.id) {
                    ShardState::Started(member)
                } else {
                    ShardState::Initializing(member)
                }
            })
            .collect()
    }

    /// The primaries allocated to node `id`, by index uuid and shard number.
    #[must_use]
    pub fn shards_of(&self, id: &str) -> BTreeSet<(String, u32)> {
        self.copies_where(|copies| copies.primary.as_deref() == Some(id))
    }

    /// The replicas allocated to node `id`, in sync or not, by index uuid and shard number.
    #[must_use]
    pub fn replicas_of(&self, id: &str) -> BTreeSet<(String, u32)> {
        self.copies_where(|copies| copies.replicas.iter().any(|node| node == id))
    }

    fn copies_where(&self, keep: impl Fn(&Copies) -> bool) -> BTreeSet<(String, u32)> {
        self.allocation
            .iter()
            .flat_map(|(uuid, shards)| {
                shards
                    .iter()
                    .zip(0_u32..)
                    .filter(|(copies, _)| keep(copies))
                    .map(move |(_, number)| (uuid.clone(), number))
            })
            .collect()
    }

    /// The live members, by node id.
    pub fn live_members(&self) -> impl Iterator<Item = &Member> {
        self.members
            .values()
            .filter(|member| self.live.contains(&member.id))
    }

    /// The member whose Raft id is `raft_id`.
    #[must_use]
    pub fn by_raft_id(&self, raft_id: u64) -> Option<&Member> {
        self.members
            .values()
            .find(|member| member.raft_id == raft_id)
    }
}

pub mod allocation;
pub mod awareness;
pub mod balancing;
mod copies;
pub mod copying;
pub mod diff;
pub mod disk;
pub mod drain;
pub mod enable;
pub mod explain;
pub mod filter;
pub mod limit;
pub mod load;
pub mod reroute;
pub mod restore;
pub mod search;
pub mod searchable;
#[cfg(test)]
mod tests;
pub mod transient;
