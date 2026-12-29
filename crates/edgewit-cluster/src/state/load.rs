//! How many shard copies each live data node holds, in all and of each index, and what they weigh when a copy goes to
//! the lightest node (ADR 0141).

use std::collections::BTreeMap;

use super::{
    ClusterState, Copies, IndexShards,
    balancing::{Balancing, ONE},
};

/// The version whose nodes weigh each index's copies apart, and apply [`super::limit`].
pub const SINCE: (u64, u64) = (7, 9);

/// What a node weighs, in millionths of [`Balancing`]'s own millionths.
pub type Weight = u128;

/// What a node weighs more for a new copy when it holds its share of the index's copies, or of its primaries, as
/// OpenSearch's allocation constraints say.
const SHARE_HELD: u64 = 1_000_000;

/// How the nodes weigh copies, by what the oldest member knows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum By {
    /// Their count alone.
    #[default]
    Count,
    /// Those of the index apart ([`SINCE`]).
    Index,
    /// As the cluster settings say ([`balancing::SINCE`]).
    Settings,
}

/// The copies on each live data node. OpenSearch subtracts the cluster's averages from the weights; they are the same
/// for every node, so they are left out.
#[derive(Debug, Clone, Default)]
pub struct Load {
    nodes: BTreeMap<String, usize>,
    /// By index uuid, then node.
    indices: BTreeMap<String, BTreeMap<String, usize>>,
    /// The primaries among them.
    primaries: Primaries,
    /// How many copies and primaries each index should have, by uuid.
    wanted: BTreeMap<String, (usize, usize)>,
    by: By,
    balancing: Balancing,
}

/// How many primaries each node holds, in all and of each index.
#[derive(Debug, Clone, Default)]
struct Primaries {
    nodes: BTreeMap<String, usize>,
    /// By index uuid, then node.
    indices: BTreeMap<String, BTreeMap<String, usize>>,
}

/// The part of `all` each of `nodes` nodes has, rounded up, when it may have `more` millionths above it.
fn share(all: usize, nodes: usize, more: u64) -> usize {
    let one = u128::from(ONE);
    let all = all as u128 * (one + u128::from(more));
    let share = all.div_ceil(one * nodes.max(1) as u128);
    usize::try_from(share).unwrap_or(usize::MAX)
}

impl Load {
    /// The copies `state` allocates. One that moves counts on the node it moves to, once every member does it so.
    #[must_use]
    pub fn new(state: &ClusterState) -> Self {
        let members = state.members.values();
        let data = members.filter(|member| state.is_holder(member));
        let by = if state.has_balancing() {
            By::Settings
        } else if state.all_have(SINCE) {
            By::Index
        } else {
            By::Count
        };
        let wanted = |index: &IndexShards| {
            let of = |copies: u32| usize::try_from(copies).unwrap_or(usize::MAX);
            let copies = of(index.replicas).saturating_add(of(index.search.copies));
            let primaries = of(index.shards);
            (
                primaries.saturating_mul(copies.saturating_add(1)),
                primaries,
            )
        };
        let indices = state.metadata.indices.iter();
        let mut load = Self {
            nodes: data.map(|member| (member.id.clone(), 0)).collect(),
            wanted: indices
                .map(|(uuid, index)| (uuid.clone(), wanted(index)))
                .collect(),
            by,
            balancing: state.balancing(),
            ..Self::default()
        };
        for (uuid, shards) in &state.allocation {
            for copies in shards {
                let moving = copies.moving.as_ref().filter(|_| by == By::Settings);
                let leaves = |node: &String| moving.is_some_and(|moving| moving.from == *node);
                for node in copies.holders().filter(|node| !leaves(node)) {
                    load.add(uuid, node);
                }
                let primary = copies.primary.as_ref();
                let there = match moving {
                    Some(moving) if primary == Some(&moving.from) => Some(&moving.to),
                    _ => primary,
                };
                if let Some(node) = there {
                    load.add_primary(uuid, node);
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

    /// Counts one of the copies of index `uuid` on `node` as its shard's primary.
    pub fn add_primary(&mut self, uuid: &str, node: &str) {
        if !self.nodes.contains_key(node) {
            return;
        }
        let of_index = self.primaries.indices.entry(uuid.to_owned()).or_default();
        *of_index.entry(node.to_owned()).or_default() += 1;
        *self.primaries.nodes.entry(node.to_owned()).or_default() += 1;
    }

    /// Counts a copy of index `uuid`, its shard's primary or not, on node `to` instead of `from`.
    pub(super) fn shift(&mut self, uuid: &str, (from, to): (&str, &str), primary: bool) {
        let one_less = |count: Option<&mut usize>| {
            if let Some(count) = count {
                *count = count.saturating_sub(1);
            }
        };
        one_less(self.nodes.get_mut(from));
        one_less(
            self.indices
                .get_mut(uuid)
                .and_then(|nodes| nodes.get_mut(from)),
        );
        self.add(uuid, to);
        if primary {
            let Primaries { nodes, indices } = &mut self.primaries;
            one_less(nodes.get_mut(from));
            one_less(indices.get_mut(uuid).and_then(|nodes| nodes.get_mut(from)));
            self.add_primary(uuid, to);
        }
    }

    /// The primaries on `node`: those of index `uuid`, and all of them.
    pub(super) fn primaries(&self, uuid: &str, node: &str) -> (usize, usize) {
        let count = |nodes: &BTreeMap<String, usize>| nodes.get(node).copied().unwrap_or(0);
        let Primaries { nodes, indices } = &self.primaries;
        (indices.get(uuid).map_or(0, count), count(nodes))
    }

    /// The most primaries a node should hold: its part of them all, and `more` millionths above it.
    pub(super) fn share_of_primaries(&self, more: u64) -> usize {
        let all = self.wanted.values().map(|(_, primaries)| primaries).sum();
        share(all, self.nodes.len(), more)
    }

    /// Whether moving a copy of index `uuid` from node `from` to `to` evens out what they hold.
    #[must_use]
    pub fn improves(&self, uuid: &str, from: &str, to: &str) -> bool {
        let weight = |id: &str| {
            let mut weights = self.weights(uuid);
            weights
                .find(|(_, node)| *node == id)
                .map_or(0, |(weight, _)| weight)
        };
        weight(from) > weight(to).saturating_add(self.threshold())
    }

    /// How much heavier than another a node must be for a copy to move. A threshold below 1 counts as 1, as in
    /// OpenSearch: moving a copy between two nodes that differ by less only swaps them.
    #[must_use]
    pub fn threshold(&self) -> Weight {
        if self.by == By::Count {
            return 1;
        }
        let Balancing {
            shard,
            index,
            threshold,
            ..
        } = self.balancing;
        u128::from(threshold.max(ONE)) * u128::from(shard + index)
    }

    /// Whether an index's own copies weigh.
    #[must_use]
    pub fn by_index(&self) -> bool {
        self.by >= By::Index
    }

    /// The live data nodes and what each weighs for index `uuid`.
    fn weights(&self, uuid: &str) -> impl Iterator<Item = (Weight, &String)> {
        let index = self.indices.get(uuid);
        let Balancing {
            shard,
            index: of_index,
            ..
        } = self.balancing;
        self.nodes.iter().map(move |(node, total)| {
            let total = *total as u128;
            if self.by == By::Count {
                return (total, node);
            }
            let own = index
                .and_then(|nodes| nodes.get(node))
                .copied()
                .unwrap_or(0) as u128;
            let weight = u128::from(shard) * total + u128::from(of_index) * own;
            (weight * u128::from(ONE), node)
        })
    }

    /// What a node weighs more when a new copy of index `uuid` is placed, for what it holds its share of already. What is
    /// the same for every node is looked up once.
    fn held(&self, uuid: &str) -> impl Fn(&str) -> Weight {
        let applies = self.by == By::Settings;
        let nodes = self.nodes.len();
        let (copies, primaries) = self.wanted.get(uuid).copied().unwrap_or_default();
        let own = self.indices.get(uuid);
        let own_primaries = self.primaries.indices.get(uuid);
        let even = self.balancing.primaries.of_index;
        let share_of_all = if applies && even {
            self.share_of_primaries(0)
        } else {
            0
        };
        let (copies, primaries) = (share(copies, nodes, 0), share(primaries, nodes, 0));
        let of_one = u128::from(self.balancing.shard + self.balancing.index) * u128::from(ONE);
        move |node| {
            if !applies {
                return 0;
            }
            let on = |counts: Option<&BTreeMap<String, usize>>| {
                counts.and_then(|counts| counts.get(node)).copied()
            };
            let has = |counts, share| on(counts).unwrap_or(0) >= share;
            let faults = [
                (has(own, copies), SHARE_HELD),
                (even && has(own_primaries, primaries), SHARE_HELD),
                (
                    even && has(Some(&self.primaries.nodes), share_of_all),
                    self.balancing.penalty,
                ),
            ];
            let held = faults.into_iter().filter(|(held, _)| *held);
            held.fold(0, |sum: u128, (_, more)| {
                sum.saturating_add(u128::from(more).saturating_mul(of_one))
            })
        }
    }

    /// The live data nodes from the lightest for index `uuid`, by id among equals, with their weights.
    #[must_use]
    pub fn lightest(&self, uuid: &str) -> Vec<(Weight, &String)> {
        let mut weighed: Vec<_> = self.weights(uuid).collect();
        weighed.sort_unstable();
        weighed
    }

    /// The lightest node for index `uuid`, by id among equals, that holds none of `copies` and `takes` one of them:
    /// a `new` one, or one that moves.
    pub fn target(
        &self,
        uuid: &str,
        (copies, new): (&Copies, bool),
        takes: impl Fn(&String) -> bool,
    ) -> Option<String> {
        let mut best: Option<(Weight, &String)> = None;
        let held = self.held(uuid);
        for (weight, node) in self.weights(uuid) {
            // What it holds makes no node lighter.
            if best.is_some_and(|(least, _)| weight >= least) {
                continue;
            }
            let held = if new { held(node) } else { 0 };
            let weight = weight.saturating_add(held);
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
