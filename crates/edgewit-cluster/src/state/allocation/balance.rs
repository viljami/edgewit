//! Moving copies to even out what the nodes hold (ADR 0141): in all, and of each index, as OpenSearch's balanced
//! allocator weighs them. Each move makes the sum of the squared counts smaller, so moving ends.

use super::{Move, Rules};
use crate::state::{
    ClusterState, Copies,
    awareness::Placing,
    disk::Level,
    load::{Load, THRESHOLD},
};

/// A copy to move: its index, its shard number and its nodes.
struct Found<'a> {
    /// How much lighter the target is.
    gain: usize,
    uuid: &'a String,
    shard: usize,
    from: String,
    to: String,
}

/// Starts the move that evens out the most, when every shard has all its copies in sync: a copy of the index whose
/// nodes differ most in weight, a replica before a primary.
pub(super) fn balance(state: &mut ClusterState, load: &Load, rules: &Rules) {
    if !state.is_settled() {
        return;
    }
    let mut best: Option<Found<'_>> = None;
    let enables = state.enables();
    for (uuid, shards) in &state.allocation {
        let enable = enables.of(uuid);
        let found = [false, true]
            .into_iter()
            .filter(|primary| enable.rebalances(*primary))
            .find_map(|primary| find(state, load, rules, (uuid, shards), primary));
        if let Some(found) = found
            && best.as_ref().is_none_or(|best| found.gain > best.gain)
        {
            best = Some(found);
        }
    }
    let Some(Found {
        uuid,
        shard,
        from,
        to,
        ..
    }) = best
    else {
        return;
    };
    let uuid = uuid.clone();
    let shards = state.allocation.get_mut(&uuid);
    if let Some(copies) = shards.and_then(|shards| shards.get_mut(shard)) {
        copies.replicas.push(to.clone());
        copies.moving = Some(Move { from, to });
    }
}

/// The primary, or a replica, of index `uuid` to move from its heaviest node to its lightest that may take it.
fn find<'a>(
    state: &ClusterState,
    load: &Load,
    rules: &Rules,
    (uuid, shards): (&'a String, &[Copies]),
    primary: bool,
) -> Option<Found<'a>> {
    let nodes = load.lightest(uuid);
    let is_on = |copies: &Copies, node: &String| {
        if primary {
            copies.primary.as_ref() == Some(node)
        } else {
            copies.replicas.contains(node)
        }
    };
    let holds = |copies: &Copies, node: &String| {
        copies.primary.as_ref() == Some(node) || copies.replicas.contains(node)
    };
    nodes.iter().find_map(|&(light, to)| {
        if state.over_limit(load, uuid, to, true).is_some() {
            return None;
        }
        let heavier = nodes.iter().rev();
        heavier
            .take_while(|(heavy, _)| *heavy > light + THRESHOLD)
            .find_map(|&(heavy, from)| {
                let shard = shards.iter().position(|copies| {
                    is_on(copies, from)
                        && !holds(copies, to)
                        && rules.allow(uuid, copies, to, (Level::Low, Placing::From(from)))
                })?;
                Some(Found {
                    gain: heavy - light,
                    uuid,
                    shard,
                    from: from.clone(),
                    to: to.clone(),
                })
            })
    })
}

#[cfg(test)]
mod tests;
