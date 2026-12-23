//! How many shard copies each live data node holds, in all and of each index, and what they weigh when a copy goes to
//! the lightest node (ADR 0141).

use std::collections::BTreeMap;

use super::{ClusterState, Copies};

/// The version whose nodes weigh each index's copies apart, and apply [`super::limit`].
pub const SINCE: (u64, u64) = (7, 8);

/// What a copy on the node weighs for every index, and what one of the same index adds: OpenSearch's defaults
/// `cluster.routing.allocation.balance.shard` (0.45) and `balance.index` (0.55), in twentieths.
const SHARD: usize = 9;
const OF_INDEX: usize = 11;

/// How much heavier than another a node must be for a copy to move: OpenSearch's default
/// `cluster.routing.allocation.balance.threshold` (1.0), in twentieths.
pub const THRESHOLD: usize = 20;

/// The copies on each live data node. OpenSearch subtracts the cluster's averages from the weights; they are the same
/// for every node, so they are left out.
#[derive(Debug, Clone, Default)]
pub struct Load {
    nodes: BTreeMap<String, usize>,
    /// By index uuid, then node.
    indices: BTreeMap<String, BTreeMap<String, usize>>,
    /// Whether an index's own copies weigh: once every member does it.
    by_index: bool,
}

impl Load {
    /// The copies `state` allocates.
    #[must_use]
    pub fn new(state: &ClusterState) -> Self {
        let members = state.members.values();
        let data = members.filter(|member| member.is_data() && state.live.contains(&member.id));
        let mut load = Self {
            nodes: data.map(|member| (member.id.clone(), 0)).collect(),
            indices: BTreeMap::new(),
            by_index: state.all_have(SINCE),
        };
        for (uuid, shards) in &state.allocation {
            for copies in shards {
                for node in copies.primary.iter().chain(&copies.replicas) {
                    load.add(uuid, node);
                }
            }
        }
        load
    }

    /// The live data nodes, by id.
    pub fn nodes(&self) -> impl Iterator<Item = &String> {
        self.nodes.keys()
    }

    /// Whether `node` is a live data node.
    #[must_use]
    pub fn has(&self, node: &str) -> bool {
        self.nodes.contains_key(node)
    }

    /// The copies on `node`.
    #[must_use]
    pub fn total(&self, node: &str) -> usize {
        self.nodes.get(node).copied().unwrap_or(0)
    }

    /// The copies of index `uuid` on `node`.
    #[must_use]
    pub fn of(&self, uuid: &str, node: &str) -> usize {
        let index = self.indices.get(uuid);
        index
            .and_then(|nodes| nodes.get(node))
            .copied()
            .unwrap_or(0)
    }

    /// Counts one more copy of index `uuid` on `node`, when it is a live data node.
    pub fn add(&mut self, uuid: &str, node: &str) {
        let Some(count) = self.nodes.get_mut(node) else {
            return;
        };
        *count += 1;
        if !self.indices.contains_key(uuid) {
            self.indices.insert(uuid.to_owned(), BTreeMap::new());
        }
        if let Some(index) = self.indices.get_mut(uuid) {
            *index.entry(node.to_owned()).or_default() += 1;
        }
    }

    /// Whether moving a copy of index `uuid` from node `from` to `to` evens out what they hold.
    #[must_use]
    pub fn improves(&self, uuid: &str, from: &str, to: &str) -> bool {
        let more = if self.by_index { THRESHOLD } else { 1 };
        let weight = |id: &str| {
            let mut weights = self.weights(uuid);
            weights
                .find(|(_, node)| *node == id)
                .map_or(0, |(weight, _)| weight)
        };
        weight(from) > weight(to) + more
    }

    /// Whether an index's own copies weigh.
    #[must_use]
    pub fn by_index(&self) -> bool {
        self.by_index
    }

    /// The live data nodes and what each weighs for index `uuid`.
    fn weights(&self, uuid: &str) -> impl Iterator<Item = (usize, &String)> {
        let index = self.indices.get(uuid).filter(|_| self.by_index);
        let each = if self.by_index { SHARD } else { 1 };
        self.nodes.iter().map(move |(node, total)| {
            let own = index.and_then(|nodes| nodes.get(node)).unwrap_or(&0);
            (each * total + OF_INDEX * own, node)
        })
    }

    /// The live data nodes from the lightest for index `uuid`, by id among equals, with their weights.
    #[must_use]
    pub fn lightest(&self, uuid: &str) -> Vec<(usize, &String)> {
        let mut weighed: Vec<_> = self.weights(uuid).collect();
        weighed.sort_unstable();
        weighed
    }

    /// The lightest node for index `uuid`, by id among equals, that holds none of `copies` and `takes` one of them.
    pub fn target(
        &self,
        uuid: &str,
        copies: &Copies,
        takes: impl Fn(&String) -> bool,
    ) -> Option<String> {
        let mut best: Option<(usize, &String)> = None;
        for (weight, node) in self.weights(uuid) {
            if best.is_none_or(|(least, _)| weight < least)
                && copies.primary.as_ref() != Some(node)
                && !copies.replicas.contains(node)
                && takes(node)
            {
                best = Some((weight, node));
            }
        }
        best.map(|(_, node)| node.clone())
    }
}

#[cfg(test)]
mod tests;
