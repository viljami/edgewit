//! Moving copies off nodes they may no longer stay on: a disk past the high watermark (ADR 0055), or a node the
//! allocation filters now rule out for the index (ADR 0057), or a node whose awareness value holds more than its share
//! of the shard's copies (ADR 0058), as OpenSearch's deciders say a shard cannot remain.

use std::collections::BTreeMap;

use super::{Fits, Levels, Move, fits};
use crate::state::{
    ClusterState, Copies,
    awareness::{Placing, Spread},
    disk::Level,
    enable::Copy,
};

/// The version that moves copies off full disks.
const SINCE: (u64, u64) = (3, 16);

/// Starts one move of a copy that may not stay on its node to the live data node with the fewest copies that is
/// below the low watermark, passes the index's filters and awareness, and holds no copy of that shard: a replica
/// before a primary.
/// Only copies `cluster.routing.allocation.enable` allows (ADR 0133), and only while no copy is moving or being copied, so one move runs at a time. Whether a move started.
pub(super) fn evacuate(
    state: &mut ClusterState,
    nodes: &BTreeMap<String, usize>,
    levels: &Levels,
    allowed: &Fits,
    spread: &Spread,
) -> bool {
    let copies = || {
        state
            .allocation
            .iter()
            .flat_map(|(uuid, shards)| shards.iter().map(move |copies| (uuid, copies)))
    };
    let quiet = copies().all(|(_, copies)| {
        copies.moving.is_none()
            && copies
                .replicas
                .iter()
                .all(|node| copies.in_sync.contains(node))
    });
    // A node of 3.15 does not move copies off full disks; while one is a member, no node does.
    if !quiet || !state.all_run(SINCE) {
        return false;
    }
    let full = |node: &String| {
        nodes.contains_key(node) && levels.get(node).is_some_and(|level| *level >= Level::High)
    };
    let leaves = |uuid: &String, copies: &Copies, node: &String| {
        full(node)
            || (nodes.contains_key(node)
                && (!fits(allowed, uuid, node)
                    || !spread.allows(uuid, copies, node, Placing::Stays)))
    };
    let mut load: BTreeMap<&String, usize> = nodes.keys().map(|node| (node, 0)).collect();
    for (_, copies) in copies() {
        for node in copies.primary.iter().chain(&copies.replicas) {
            if let Some(count) = load.get_mut(node) {
                *count += 1;
            }
        }
    }
    let room = |node: &String| levels.get(node).is_none_or(|level| *level < Level::Low);
    let target = |uuid: &String, copies: &Copies, from: &String| {
        load.iter()
            .filter(|(node, _)| {
                room(node)
                    && fits(allowed, uuid, node)
                    && spread.allows(uuid, copies, node, Placing::From(from))
                    && copies.primary.as_ref() != Some(**node)
                    && !copies.replicas.contains(**node)
            })
            .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
            .map(|(node, _)| (*node).clone())
    };
    let find = |on: &dyn Fn(&Copies) -> Vec<&String>| {
        copies().enumerate().find_map(|(position, (uuid, copies))| {
            on(copies)
                .into_iter()
                .find(|node| leaves(uuid, copies, node))
                .and_then(|from| Some((position, from.clone(), target(uuid, copies, from)?)))
        })
    };
    let enable = state.enable();
    let Some((position, from, to)) = enable
        .allocates(Copy::Replica)
        .then(|| find(&|copies| copies.replicas.iter().collect()))
        .flatten()
        .or_else(|| {
            enable
                .allocates(Copy::Primary)
                .then(|| find(&|copies| copies.primary.iter().collect()))
                .flatten()
        })
    else {
        return false;
    };
    let Some(copies) = state.allocation.values_mut().flatten().nth(position) else {
        return false;
    };
    copies.replicas.push(to.clone());
    copies.moving = Some(Move { from, to });
    true
}

#[cfg(test)]
mod tests;
