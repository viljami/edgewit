//! Which shard copies may be allocated and rebalanced (ADR 0133), as OpenSearch's `enable` decider:
//! `cluster.routing.allocation.enable` and `cluster.routing.rebalance.enable`.

use serde::{Deserialize, Serialize};

/// The setting that says which copies may be allocated to a node, by a move included.
pub const ALLOCATION: &str = "cluster.routing.allocation.enable";

/// The setting that says which copies may move only to even out how many each node holds.
pub const REBALANCE: &str = "cluster.routing.rebalance.enable";

/// The first version that applies them, and [`super::transient`]; the cluster manager publishes them once every
/// member runs it.
pub const SINCE: (u64, u64) = (6, 0);

/// The values of [`ALLOCATION`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Allocation {
    #[default]
    All,
    /// Primaries, moved ones included.
    Primaries,
    /// Only a primary that was never on a node: a new index's.
    NewPrimaries,
    None,
}

/// The values of [`REBALANCE`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rebalance {
    #[default]
    All,
    Primaries,
    Replicas,
    None,
}

/// A copy to put on a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copy {
    /// A primary no node ever held.
    NewPrimary,
    Primary,
    Replica,
}

/// What the cluster settings allow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enable {
    #[serde(default)]
    pub allocation: Allocation,
    #[serde(default)]
    pub rebalance: Rebalance,
}

impl Enable {
    /// What the settings read with `get` allow, in any case, as OpenSearch reads them; everything when unset.
    #[must_use]
    pub fn from_settings(get: impl Fn(&str) -> Option<String>) -> Self {
        let value = |name| get(name).map(|text| text.to_ascii_lowercase());
        Self {
            allocation: match value(ALLOCATION).as_deref() {
                Some("primaries") => Allocation::Primaries,
                Some("new_primaries") => Allocation::NewPrimaries,
                Some("none") => Allocation::None,
                _ => Allocation::All,
            },
            rebalance: match value(REBALANCE).as_deref() {
                Some("primaries") => Rebalance::Primaries,
                Some("replicas") => Rebalance::Replicas,
                Some("none") => Rebalance::None,
                _ => Rebalance::All,
            },
        }
    }

    /// Whether both settings allow everything.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether `copy` may be put on a node.
    #[must_use]
    pub fn allocates(self, copy: Copy) -> bool {
        match self.allocation {
            Allocation::All => true,
            Allocation::Primaries => copy != Copy::Replica,
            Allocation::NewPrimaries => copy == Copy::NewPrimary,
            Allocation::None => false,
        }
    }

    /// Whether a started primary, or else a replica, may move only to even out the nodes.
    #[must_use]
    pub fn rebalances(self, primary: bool) -> bool {
        self.allocates(if primary {
            Copy::Primary
        } else {
            Copy::Replica
        }) && match self.rebalance {
            Rebalance::All => true,
            Rebalance::Primaries => primary,
            Rebalance::Replicas => !primary,
            Rebalance::None => false,
        }
    }

    /// Why the `enable` decider allows `copy` or not, in OpenSearch's words.
    #[must_use]
    pub fn explain(self, copy: Copy) -> &'static str {
        match (self.allocation, self.allocates(copy)) {
            (Allocation::All, _) => "all allocations are allowed",
            (Allocation::Primaries, true) => "primary allocations are allowed",
            (Allocation::Primaries, false) => {
                "replica allocations are forbidden due to cluster setting \
                 [cluster.routing.allocation.enable=primaries]"
            }
            (Allocation::NewPrimaries, true) => "new primary allocations are allowed",
            (Allocation::NewPrimaries, false) => {
                "non-new primary allocations are forbidden due to cluster setting \
                 [cluster.routing.allocation.enable=new_primaries]"
            }
            (Allocation::None, _) => {
                "no allocations are allowed due to cluster setting [cluster.routing.allocation.enable=none]"
            }
        }
    }
}

#[cfg(test)]
mod tests;
