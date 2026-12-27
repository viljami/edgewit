//! Nodes that are drained for a deployment (ADR 0405), as OpenSearch's `deployment` decider: no primary is put on them,
//! and those they have move off. Replicas stay, and may still come.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{ClusterState, Member};

/// The first version that keeps primaries off nodes that are drained; the cluster manager publishes them once every
/// member runs it.
pub const SINCE: (u64, u64) = (25, 11);

/// OpenSearch's reason against a primary on a drained node.
pub(super) const REFUSAL: &str =
    "cannot allocate primary shard to node with deployment state [DRAIN]";

/// What the deployments under way drain: for each, the `node.attr.*` values that a node has all of when it is meant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drains(pub Vec<BTreeMap<String, String>>);

impl Drains {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a deployment drains `member`.
    #[must_use]
    pub fn cover(&self, member: &Member) -> bool {
        self.0.iter().any(|wanted| {
            wanted
                .iter()
                .all(|(name, value)| member.attributes.get(name) == Some(value))
        })
    }
}

impl ClusterState {
    /// The members that are drained; none before every member runs [`SINCE`].
    pub(super) fn drained(&self) -> BTreeSet<String> {
        if self.metadata.drains.is_empty() || !self.all_have(SINCE) {
            return BTreeSet::new();
        }
        let members = self.members.values();
        let drained = members.filter(|member| self.metadata.drains.cover(member));
        drained.map(|member| member.id.clone()).collect()
    }
}

#[cfg(test)]
mod tests;
