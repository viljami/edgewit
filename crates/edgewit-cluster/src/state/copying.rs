//! How many copies are on their way at once: to a node, from a node, and in the whole cluster (ADR 0482).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{ClusterState, Copies};

/// How many copies a node sends, and takes, at once, where the two settings after it do not say it.
pub const AT_ONCE: &str = "cluster.routing.allocation.node_concurrent_recoveries";
pub const TAKEN: &str = "cluster.routing.allocation.node_concurrent_incoming_recoveries";
pub const SENT: &str = "cluster.routing.allocation.node_concurrent_outgoing_recoveries";
/// How many copies move at once in the whole cluster.
pub const MOVING: &str = "cluster.routing.allocation.cluster_concurrent_recoveries";

/// The version whose nodes empty a node by more than one copy at a time.
pub const SINCE: (u64, u64) = (34, 0);

/// What the cluster settings say about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// [`TAKEN`]
    pub taken: usize,
    /// [`SENT`]
    pub sent: usize,
    /// [`MOVING`]; `None` for no limit.
    pub moving: Option<usize>,
}

/// OpenSearch's defaults.
impl Default for Limits {
    fn default() -> Self {
        Self {
            taken: 2,
            sent: 2,
            moving: None,
        }
    }
}

impl Limits {
    /// What the settings say, each read with `value`; one that is unset or cannot be read is OpenSearch's default.
    pub fn from_settings(value: impl Fn(&str) -> Option<String>) -> Self {
        let default = Self::default();
        let read = |name| value(name).and_then(|text| text.parse().ok());
        let both = read(AT_ONCE);
        Self {
            taken: read(TAKEN).or(both).unwrap_or(default.taken),
            sent: read(SENT).or(both).unwrap_or(default.sent),
            // Below 0 is no limit.
            moving: read(MOVING),
        }
    }

    /// Whether they are the defaults.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The copies that are on their way.
pub struct Copying {
    limits: Limits,
    /// How many each node takes, and how many it sends.
    taken: BTreeMap<String, usize>,
    sent: BTreeMap<String, usize>,
    moving: usize,
}

impl Copying {
    /// Those of `state` now.
    #[must_use]
    pub fn of(state: &ClusterState) -> Self {
        let mut copying = Self {
            limits: state.metadata.copying,
            taken: BTreeMap::new(),
            sent: BTreeMap::new(),
            moving: state.moving(),
        };
        for copies in state.allocation.values().flatten() {
            for node in copies.behind() {
                copying.count(copies, node);
            }
        }
        copying
    }

    /// Whether one more copy of the shard of `copies` may move to `node`. A primary sends it.
    #[must_use]
    pub fn has_room(&self, copies: &Copies, node: &str) -> bool {
        let of =
            |nodes: &BTreeMap<String, usize>, node: &str| nodes.get(node).copied().unwrap_or(0);
        let sender = copies.primary.as_deref().unwrap_or_default();
        self.limits.moving.is_none_or(|most| self.moving < most)
            && of(&self.taken, node) < self.limits.taken
            && of(&self.sent, sender) < self.limits.sent
    }

    /// One more copy of the shard of `copies` moves to `node`.
    pub fn start(&mut self, copies: &Copies, node: &str) {
        self.moving += 1;
        self.count(copies, node);
    }

    fn count(&mut self, copies: &Copies, node: &str) {
        *self.taken.entry(node.to_owned()).or_default() += 1;
        if let Some(primary) = &copies.primary {
            *self.sent.entry(primary.clone()).or_default() += 1;
        }
    }
}

impl Copies {
    /// The nodes whose replica is still being copied.
    pub fn behind(&self) -> impl Iterator<Item = &String> {
        self.replicas
            .iter()
            .filter(|node| !self.in_sync.contains(*node))
    }
}

#[cfg(test)]
mod tests;
