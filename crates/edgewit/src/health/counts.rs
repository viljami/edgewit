//! The health of a cluster, an index or a shard, counted by OpenSearch's rules.

use std::sync::Arc;

use axum::response::{IntoResponse, Response};
use edgewit_cluster::{
    ClusterState,
    state::{Kind, ShardState},
};
use edgewit_core::{catalog::IndexMeta, engine::Engine};

use crate::{cluster::Cluster, indices::blocking};

/// The cluster's shard counts and status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Health {
    pub status: Status,
    pub nodes: u64,
    pub data_nodes: u64,
    pub primaries: u64,
    pub active: u64,
    pub initializing: u64,
    /// Copies moving to another node to balance the nodes (ADR 0024).
    pub relocating: u64,
    pub unassigned: u64,
    /// Unassigned replicas waiting for the node that left with them (ADR 0051).
    pub delayed: u64,
}

/// A health status, ordered from worst to best.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Red,
    Yellow,
    #[default]
    Green,
}

impl Status {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Yellow => "yellow",
            Self::Green => "green",
        }
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "red" => Some(Self::Red),
            "yellow" => Some(Self::Yellow),
            "green" => Some(Self::Green),
            _ => None,
        }
    }
}

impl Health {
    /// The health of every index the catalog holds. Before recovery ends it is red, also without an index, and the
    /// primaries are initializing.
    #[must_use]
    pub fn of(engine: &Engine) -> Self {
        Self::of_indices(engine, &engine.catalog().list())
    }

    /// The health of the indices `metas` on one node.
    #[must_use]
    pub fn of_indices(engine: &Engine, metas: &[IndexMeta]) -> Self {
        let recovered = engine.is_recovered();
        let (mut primaries, mut unassigned) = (0, 0);
        for meta in metas {
            let shards = u64::from(meta.settings.number_of_shards);
            primaries += shards;
            let settings = &meta.settings;
            unassigned += shards * u64::from(settings.number_of_replicas);
            unassigned += shards * u64::from(settings.number_of_search_replicas());
        }
        let status = if !recovered {
            Status::Red
        } else if unassigned > 0 {
            Status::Yellow
        } else {
            Status::Green
        };
        Self {
            status,
            nodes: 1,
            data_nodes: 1,
            primaries: if recovered { primaries } else { 0 },
            active: if recovered { primaries } else { 0 },
            initializing: if recovered { 0 } else { primaries },
            relocating: 0,
            unassigned,
            delayed: 0,
        }
    }

    /// The health of a cluster by OpenSearch's rules: red while a primary is unassigned (its node is gone), yellow
    /// while another copy is unassigned or still being copied, green otherwise.
    #[must_use]
    pub fn of_cluster(state: &ClusterState) -> Self {
        Self::of_cluster_indices(state, |_| true)
    }

    /// The health of the indices of a cluster whose uuid `keep` accepts.
    #[must_use]
    pub fn of_cluster_indices(state: &ClusterState, keep: impl Fn(&str) -> bool) -> Self {
        let live: Vec<_> = state.live_members().collect();
        let mut sum = Self {
            nodes: live.len() as u64,
            data_nodes: live.iter().filter(|member| member.is_data()).count() as u64,
            ..Self::default()
        };
        for (uuid, index) in state.metadata.indices.iter().filter(|(uuid, _)| keep(uuid)) {
            for number in 0..index.shards {
                sum.add(&Self::of_cluster_shard(state, (uuid, number)));
            }
        }
        sum
    }

    /// The health of one shard of a cluster's index. The copies that search are all that a search-only index has, so it
    /// is red without one of them (ADR 0144).
    #[must_use]
    pub fn of_cluster_shard(state: &ClusterState, (uuid, number): (&str, u32)) -> Self {
        let mut shard = Self::default();
        // The new copy of a moving shard is counted as relocating, not as a replica.
        let target = state
            .copies(uuid, number)
            .and_then(|copies| copies.moving.as_ref())
            .map(|moving| moving.to.as_str());
        shard.relocating = u64::from(target.is_some());
        let only = state
            .metadata
            .indices
            .get(uuid)
            .is_some_and(|index| index.search.only);
        let mut red = false;
        for copy in state.listed(uuid, number) {
            match copy.state {
                ShardState::Started(_) => {
                    shard.active += 1;
                    shard.primaries += u64::from(copy.kind == Kind::Primary);
                    continue;
                }
                ShardState::Initializing(member) if Some(member.id.as_str()) == target => continue,
                ShardState::Initializing(_) => shard.initializing += 1,
                ShardState::Unassigned => {
                    shard.unassigned += 1;
                    // An allocated replica is unassigned only while its node is away and waited for.
                    shard.delayed += u64::from(copy.allocated && copy.kind == Kind::Replica);
                }
            }
            red |= copy.kind == Kind::Primary || only;
        }
        shard.status = if red {
            Status::Red
        } else if shard.initializing + shard.unassigned > 0 {
            Status::Yellow
        } else {
            Status::Green
        };
        shard
    }

    /// Adds the shards of `other`, whose nodes are the same.
    fn add(&mut self, other: &Self) {
        self.status = self.status.min(other.status);
        self.primaries += other.primaries;
        self.active += other.active;
        self.initializing += other.initializing;
        self.relocating += other.relocating;
        self.unassigned += other.unassigned;
        self.delayed += other.delayed;
    }

    /// The health of shard `number` of `meta`: the cluster's view of it in a cluster, else this node's.
    #[must_use]
    pub fn of_shard(
        engine: &Engine,
        cluster: Option<&Cluster>,
        meta: &IndexMeta,
        number: u32,
    ) -> Self {
        if let Some(cluster) = cluster {
            return Self::of_cluster_shard(&cluster.state(), (&meta.uuid, number));
        }
        let mut one = meta.clone();
        one.settings.number_of_shards = 1;
        Self::of_indices(engine, &[one])
    }

    /// The health this node reports: the cluster's in a cluster, else its own.
    ///
    /// # Errors
    ///
    /// The blocking task fails.
    pub async fn current(engine: Arc<Engine>, cluster: Option<&Cluster>) -> Result<Self, Response> {
        match cluster {
            Some(cluster) => Ok(Self::of_cluster(&cluster.state())),
            None => blocking(move || Ok(Self::of(&engine)))
                .await
                .map_err(IntoResponse::into_response),
        }
    }

    /// The health of the indices `metas` alone: the cluster's view of them in a cluster, else this node's.
    #[must_use]
    pub fn of_some(engine: &Engine, cluster: Option<&Cluster>, metas: &[IndexMeta]) -> Self {
        match cluster {
            Some(cluster) => Self::of_cluster_indices(&cluster.state(), |uuid| {
                metas.iter().any(|meta| meta.uuid == uuid)
            }),
            None => Self::of_indices(engine, metas),
        }
    }

    /// The share of shard copies that are active, in percent, computed in OpenSearch's order; 100 when there are none.
    #[must_use]
    pub fn active_percent(&self) -> f64 {
        let total = self.active + self.initializing + self.unassigned;
        if total == 0 {
            100.0
        } else {
            let float = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
            float(self.active) / float(total) * 100.0
        }
    }
}

#[cfg(test)]
mod tests;
