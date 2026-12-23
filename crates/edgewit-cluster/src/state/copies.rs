//! The copies of a shard: where each is, and which hold what.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{ClusterState, Member, search::SearchCopies};

/// One copy of a shard, as [`InSync`](super::Command::InSync) and [`Stale`](super::Command::Stale) name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyOf {
    pub uuid: String,
    pub shard: u32,
    pub node: String,
    /// The primary term the claim holds for; a claim from an older primary changes nothing.
    pub term: u64,
}

/// Where a copy of a shard is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardState<'a> {
    /// On a live node; for a replica, holding every write of its primary.
    Started(&'a Member),
    /// A replica on a live node that is being copied from its primary.
    Initializing(&'a Member),
    /// Allocated to a node that is not live, or to no node yet.
    Unassigned,
}

/// What a copy of a shard is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Primary,
    Replica,
    /// It only searches (ADR 0144).
    Search,
}

/// A copy a shard has or misses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listed<'a> {
    pub kind: Kind,
    pub state: ShardState<'a>,
    /// Allocated, although maybe to a node that is away and waited for (ADR 0051).
    pub allocated: bool,
}

impl ClusterState {
    /// Every copy shard `shard` of index `uuid` is to have: its primary, its replicas, then its search copies. Those
    /// allocated to no node yet are [`ShardState::Unassigned`].
    #[must_use]
    pub fn listed<'a>(&'a self, uuid: &str, shard: u32) -> Vec<Listed<'a>> {
        let index = self.metadata.indices.get(uuid);
        let search = index.map(|index| index.search).unwrap_or_default();
        let mut listed = Vec::new();
        let mut list = |kind, wanted: u32, states: Vec<ShardState<'a>>| {
            let missing = usize::try_from(wanted).unwrap_or(0);
            let missing = missing.saturating_sub(states.len());
            let allocated = states.into_iter().map(|state| (state, true));
            let missing = std::iter::repeat_n((ShardState::Unassigned, false), missing);
            listed.extend(allocated.chain(missing).map(|(state, allocated)| Listed {
                kind,
                state,
                allocated,
            }));
        };
        if !search.only {
            list(Kind::Primary, 1, vec![self.shard(uuid, shard)]);
            let replicas = index.map_or(0, |index| index.replicas);
            list(Kind::Replica, replicas, self.replicas(uuid, shard));
        }
        list(Kind::Search, search.copies, self.search_copies(uuid, shard));
        listed
    }
}

/// The copies of one shard: the node of its primary, the nodes of its replicas, and which replicas hold every write
/// of the primary. Without an in-sync replica, a primary stays on its node: the data is only there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copies {
    pub primary: Option<String>,
    /// OpenSearch's primary term: 1 for the first primary, one more each time a replica takes over.
    pub term: u64,
    pub replicas: Vec<String>,
    pub in_sync: BTreeSet<String>,
    /// A copy being moved to balance the nodes (ADR 0024): its new node is among `replicas` until it is in sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moving: Option<Move>,
    /// The last primary term that started from the shard's repositories (ADR 0142).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<u64>,
    /// The copies that only search (ADR 0144).
    #[serde(default, skip_serializing_if = "SearchCopies::is_empty")]
    pub search: SearchCopies,
}

impl Copies {
    /// The nodes that hold a copy, or are to.
    pub fn holders(&self) -> impl Iterator<Item = &String> {
        let copies = self.primary.iter().chain(&self.replicas);
        copies.chain(&self.search.nodes)
    }
}

/// A copy of a shard moving from one node to another; the copy on `from` is the primary or a replica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub from: String,
    pub to: String,
}
