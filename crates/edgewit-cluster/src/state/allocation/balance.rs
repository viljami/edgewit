//! Moving copies to even out what the nodes hold (ADR 0141, 0458): in all, and of each index, as OpenSearch's balanced
//! allocator weighs them, and the primaries apart when a setting says so.
//!
//! Moving ends: a move of a primary makes the sum of the squared counts of primaries smaller when they are spread apart,
//! and any other move leaves them as they are and does the same to the weights.

use super::{Move, Rules};
use crate::state::{
    ClusterState, Copies,
    awareness::Placing,
    balancing::{Balancing, Primaries},
    disk::Level,
    enable::Enables,
    load::{Load, Weight},
};

/// A copy to move: its index, its shard number and its nodes.
struct Found {
    /// How much more the node it leaves has: primaries, then weight.
    gain: (usize, Weight),
    uuid: String,
    shard: usize,
    primary: bool,
    from: String,
    to: String,
}

/// Starts the moves that even out the most, as many as may run at a time: a primary while those are not spread as the
/// settings say, then a copy of the index whose nodes differ most in weight, a replica before a primary.
pub(super) fn balance(state: &mut ClusterState, load: &Load, rules: &Rules) {
    let mut load = load.clone();
    let Balancing {
        primaries, buffer, ..
    } = state.balancing();
    let share = load.share_of_primaries(buffer);
    while state.may_balance() {
        let best = |found: &dyn Fn(&String, &[Copies]) -> Option<Found>| {
            let found = state
                .allocation
                .iter()
                .filter_map(|(uuid, shards)| found(uuid, shards));
            // The first of equals, by the index's uuid.
            found.reduce(|best, found| if found.gain > best.gain { found } else { best })
        };
        let search = Search {
            state,
            load: &load,
            rules,
            enables: state.enables(),
            primaries,
            share,
        };
        let found = best(&|uuid, shards| search.primary(uuid, shards))
            .or_else(|| best(&|uuid, shards| search.copy(uuid, shards)));
        let Some(Found {
            uuid,
            shard,
            primary,
            from,
            to,
            ..
        }) = found
        else {
            return;
        };
        let shards = state.allocation.get_mut(&uuid);
        let Some(copies) = shards.and_then(|shards| shards.get_mut(shard)) else {
            return;
        };
        load.shift(&uuid, (&from, &to), primary);
        copies.replicas.push(to.clone());
        copies.moving = Some(Move { from, to });
    }
}

/// Where the copies are now, and which nodes may take them.
#[derive(Clone, Copy)]
struct Search<'a> {
    state: &'a ClusterState,
    load: &'a Load,
    rules: &'a Rules,
    /// What asks the version of every member is read once.
    enables: Enables<'a>,
    primaries: Primaries,
    /// The most primaries a node should hold.
    share: usize,
}

impl Search<'_> {
    /// The primary of index `uuid` to move so that the primaries are spread evenly.
    fn primary(self, uuid: &String, shards: &[Copies]) -> Option<Found> {
        let Primaries { of_index, all } = self.primaries;
        if !(of_index || all) || !self.enables.of(uuid).rebalances(true) {
            return None;
        }
        let has_share = |node| self.load.primaries(uuid, node).1 >= self.share;
        let mut best: Option<Found> = None;
        for from in self.load.nodes() {
            for to in self.load.nodes() {
                let more = self.more_primaries(uuid, from, to);
                let better = best.as_ref().is_none_or(|best| more > best.gain.0);
                if more < 2 || !better || all && (!has_share(from) || has_share(to)) {
                    continue;
                }
                if let Some(found) = self.shard(uuid, shards, (true, from, to)) {
                    best = Some(Found {
                        gain: (more, 0),
                        ..found
                    });
                }
            }
        }
        best
    }

    /// The replica, or else the primary, of index `uuid` to move from its heaviest node to its lightest that may take
    /// it.
    fn copy(self, uuid: &String, shards: &[Copies]) -> Option<Found> {
        let enable = self.enables.of(uuid);
        let nodes = self.load.lightest(uuid);
        let holds = |node: &String| self.load.of(uuid, node) > 0;
        let from: Vec<_> = nodes.iter().filter(|(_, node)| holds(node)).collect();
        let has_replicas = shards.iter().any(|copies| !copies.replicas.is_empty());
        let kinds = [false, true].into_iter();
        kinds
            .filter(|primary| (*primary || has_replicas) && enable.rebalances(*primary))
            .find_map(|primary| {
                nodes.iter().find_map(|&(light, to)| {
                    let least = light.saturating_add(self.load.threshold());
                    let mut heavier = from.iter().rev().take_while(|(heavy, _)| *heavy > least);
                    heavier.find_map(|&&(heavy, from)| {
                        let found = self.shard(uuid, shards, (primary, from, to))?;
                        Some(Found {
                            gain: (0, heavy - light),
                            ..found
                        })
                    })
                })
            })
    }

    /// How many more primaries `from` has than `to`, of those that are spread evenly: all, or those of index `uuid`.
    fn more_primaries(self, uuid: &str, from: &str, to: &str) -> usize {
        let of = |node| {
            let (of_index, all) = self.load.primaries(uuid, node);
            if self.primaries.all { all } else { of_index }
        };
        of(from).saturating_sub(of(to))
    }

    /// The first shard of index `uuid` whose primary, or a replica, may move `from` a node `to` another.
    fn shard(
        self,
        uuid: &String,
        shards: &[Copies],
        (primary, from, to): (bool, &String, &String),
    ) -> Option<Found> {
        let Primaries { of_index, all } = self.primaries;
        if self.state.over_limit(self.load, uuid, to, true).is_some()
            || primary && (of_index || all) && self.more_primaries(uuid, from, to) < 2
        {
            return None;
        }
        let shard = shards.iter().position(|copies| {
            let holds = |node: &String| {
                copies.primary.as_ref() == Some(node) || copies.replicas.contains(node)
            };
            let is_on = holds(from) && (copies.primary.as_ref() == Some(from)) == primary;
            is_on
                && !holds(to)
                && copies.moving.is_none()
                && self.state.is_active(uuid, copies)
                && self
                    .rules
                    .allow(uuid, copies, to, (Level::Low, Placing::From(from)))
        })?;
        Some(Found {
            gain: (0, 0),
            uuid: uuid.clone(),
            shard,
            primary,
            from: from.clone(),
            to: to.clone(),
        })
    }
}

#[cfg(test)]
mod tests;
