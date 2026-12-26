//! Which shard copies may be allocated and rebalanced (ADR 0133), as OpenSearch's `enable` decider:
//! `cluster.routing.allocation.enable` and `cluster.routing.rebalance.enable`, and those of an index (ADR 0308).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::IndexShards;

/// The setting that says which copies may be allocated to a node, by a move included.
pub const ALLOCATION: &str = "cluster.routing.allocation.enable";

/// The setting that says which copies may move only to even out how many each node holds.
pub const REBALANCE: &str = "cluster.routing.rebalance.enable";

/// The first version that applies them, and [`super::transient`]; the cluster manager publishes them once every
/// member runs it.
pub const SINCE: (u64, u64) = (6, 0);

/// The first version that applies the settings of an index.
pub const SINCE_OF_INDEX: (u64, u64) = (23, 3);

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
    /// Whether `allocation` is the index's own.
    #[serde(skip)]
    of_index: bool,
}

/// What the settings of an index allow, `index.routing.{allocation,rebalance}.enable`: `None` leaves it to the cluster.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfIndex {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allocation: Option<Allocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebalance: Option<Rebalance>,
}

impl OfIndex {
    /// What the texts of the two settings allow, in any case.
    #[must_use]
    pub fn from_settings(allocation: Option<&str>, rebalance: Option<&str>) -> Self {
        Self {
            allocation: allocation.map(Allocation::read),
            rebalance: rebalance.map(Rebalance::read),
        }
    }

    /// Whether it leaves both to the cluster.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

/// What is allowed for each index.
#[derive(Debug, Clone, Copy)]
pub struct Enables<'a> {
    pub(super) cluster: Enable,
    /// The indices, by UUID, once every member applies what they say themselves.
    pub(super) indices: Option<&'a BTreeMap<String, IndexShards>>,
}

impl Enables<'_> {
    /// What is allowed for the copies of index `uuid`.
    #[must_use]
    pub fn of(&self, uuid: &str) -> Enable {
        let index = self.indices.and_then(|indices| indices.get(uuid));
        index.map_or(self.cluster, |index| self.cluster.with(index.enable))
    }
}

impl Allocation {
    fn read(text: &str) -> Self {
        match text.to_ascii_lowercase().as_str() {
            "primaries" => Self::Primaries,
            "new_primaries" => Self::NewPrimaries,
            "none" => Self::None,
            _ => Self::All,
        }
    }
}

impl Rebalance {
    fn read(text: &str) -> Self {
        match text.to_ascii_lowercase().as_str() {
            "primaries" => Self::Primaries,
            "replicas" => Self::Replicas,
            "none" => Self::None,
            _ => Self::All,
        }
    }
}

impl Enable {
    /// What the settings read with `get` allow, in any case, as OpenSearch reads them; everything when unset.
    #[must_use]
    pub fn from_settings(get: impl Fn(&str) -> Option<String>) -> Self {
        let value = |name| get(name).unwrap_or_default();
        Self {
            allocation: Allocation::read(&value(ALLOCATION)),
            rebalance: Rebalance::read(&value(REBALANCE)),
            of_index: false,
        }
    }

    /// These, but for what `index` says itself.
    #[must_use]
    pub fn with(self, index: OfIndex) -> Self {
        Self {
            allocation: index.allocation.unwrap_or(self.allocation),
            rebalance: index.rebalance.unwrap_or(self.rebalance),
            of_index: index.allocation.is_some(),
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
    pub fn explain(self, copy: Copy) -> String {
        let (what, value) = match (self.allocation, self.allocates(copy)) {
            (Allocation::All, _) => return "all allocations are allowed".to_owned(),
            (Allocation::Primaries, true) => return "primary allocations are allowed".to_owned(),
            (Allocation::NewPrimaries, true) => {
                return "new primary allocations are allowed".to_owned();
            }
            (Allocation::Primaries, false) => ("replica allocations are forbidden", "primaries"),
            (Allocation::NewPrimaries, false) => {
                ("non-new primary allocations are forbidden", "new_primaries")
            }
            (Allocation::None, _) => ("no allocations are allowed", "none"),
        };
        let of = if self.of_index { "index" } else { "cluster" };
        format!("{what} due to {of} setting [{of}.routing.allocation.enable={value}]")
    }
}

#[cfg(test)]
mod tests;
