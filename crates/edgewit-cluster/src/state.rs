//! The cluster state (ADR 0022): the members, which of them are live, the index metadata the cluster manager
//! publishes, and where each shard lives. Every node holds the same state, built by applying the same [`Command`]s in
//! log order, so [`ClusterState::apply`] must be deterministic: it reads nothing but the state and the command.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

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
    /// Whether it holds shards.
    #[must_use]
    pub fn is_data(&self) -> bool {
        self.roles.iter().any(|role| role == "data")
    }

    /// Whether it may be elected cluster manager, and so votes.
    #[must_use]
    pub fn is_manager(&self) -> bool {
        self.roles
            .iter()
            .any(|role| role == "cluster_manager" || role == "master")
    }
}

/// An index as allocation sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexShards {
    pub name: String,
    pub shards: u32,
    pub replicas: u32,
}

/// The metadata the cluster manager publishes: the files that hold it on every node, by file name, and the indices
/// they define, by uuid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub files: BTreeMap<String, String>,
    pub indices: BTreeMap<String, IndexShards>,
}

/// What changes the state. Only the elected cluster manager proposes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// The first entry of a new cluster: its uuid.
    Bootstrap { cluster_uuid: String },
    /// A node joins, or joins again with new addresses or roles. It is live from now on.
    Join(Member),
    /// The nodes the manager hears from, by node id.
    Live(BTreeSet<String>),
    /// New metadata.
    Metadata(Metadata),
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bootstrap { cluster_uuid } => write!(f, "bootstrap {cluster_uuid}"),
            Self::Join(member) => write!(f, "join {} ({})", member.name, member.id),
            Self::Live(live) => write!(f, "live {}", live.len()),
            Self::Metadata(metadata) => write!(f, "metadata, {} indices", metadata.indices.len()),
        }
    }
}

/// Where a copy of a shard is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardState<'a> {
    /// On a live node.
    Started(&'a Member),
    /// Allocated to a node that is not live, or to no node yet.
    Unassigned,
}

/// The state every node holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterState {
    pub cluster_uuid: String,
    /// The log index of the last command applied; 0 before any.
    pub version: u64,
    /// Every node that ever joined, by node id.
    pub members: BTreeMap<String, Member>,
    /// The members the manager last heard from.
    pub live: BTreeSet<String>,
    pub metadata: Metadata,
    /// The node id each shard of an index is allocated to, by index uuid and shard number; `None` until a data node
    /// can take it. Without replicas a shard stays on its node: its data is on that node's disk.
    pub allocation: BTreeMap<String, Vec<Option<String>>>,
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
            }
            Command::Live(live) => {
                self.live = live
                    .iter()
                    .filter(|id| self.members.contains_key(*id))
                    .cloned()
                    .collect();
            }
            Command::Metadata(metadata) => self.metadata = metadata.clone(),
        }
        self.version = version;
        self.allocate();
    }

    /// Drops the allocation of deleted indices and gives every unallocated shard to the live data node holding the
    /// fewest shards (the lowest node id among equals), as OpenSearch's balanced allocator does for a new index.
    /// Allocated shards never move.
    fn allocate(&mut self) {
        let indices = &self.metadata.indices;
        self.allocation.retain(|uuid, _| indices.contains_key(uuid));
        let mut load: BTreeMap<String, usize> = self
            .members
            .values()
            .filter(|member| member.is_data() && self.live.contains(&member.id))
            .map(|member| (member.id.clone(), 0))
            .collect();
        for node in self.allocation.values().flatten().flatten() {
            if let Some(count) = load.get_mut(node) {
                *count += 1;
            }
        }
        for (uuid, index) in indices {
            let shards = self.allocation.entry(uuid.clone()).or_default();
            let wanted = usize::try_from(index.shards).unwrap_or(usize::MAX);
            shards.resize(wanted, None);
            for slot in shards.iter_mut().filter(|slot| slot.is_none()) {
                let Some((node, count)) = load
                    .iter_mut()
                    .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)))
                else {
                    break;
                };
                *count += 1;
                *slot = Some(node.clone());
            }
        }
    }

    /// The node shard `shard` of index `uuid` is allocated to, live or not.
    #[must_use]
    pub fn allocated(&self, uuid: &str, shard: u32) -> Option<&Member> {
        let node = self
            .allocation
            .get(uuid)?
            .get(usize::try_from(shard).ok()?)?
            .as_ref()?;
        self.members.get(node)
    }

    /// Where the primary of shard `shard` of index `uuid` is.
    #[must_use]
    pub fn shard(&self, uuid: &str, shard: u32) -> ShardState<'_> {
        match self.allocated(uuid, shard) {
            Some(member) if self.live.contains(&member.id) => ShardState::Started(member),
            _ => ShardState::Unassigned,
        }
    }

    /// The shards allocated to node `id`, by index uuid and shard number.
    #[must_use]
    pub fn shards_of(&self, id: &str) -> BTreeSet<(String, u32)> {
        self.allocation
            .iter()
            .flat_map(|(uuid, shards)| {
                shards
                    .iter()
                    .zip(0_u32..)
                    .filter(|(node, _)| node.as_deref() == Some(id))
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

#[cfg(test)]
mod tests;
