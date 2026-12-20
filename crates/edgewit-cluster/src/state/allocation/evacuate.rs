//! Moving copies off a disk past the high watermark (ADR 0055), as OpenSearch's disk threshold decider does when a
//! shard can no longer remain on its node.

use std::collections::BTreeMap;

use super::{Levels, Move};
use crate::state::{ClusterState, Copies, disk::Level};

/// The version that moves copies off full disks.
const SINCE: (u64, u64) = (3, 16);

/// Starts one move of a copy from a node past the high watermark to the live data node with the fewest copies that
/// is below the low watermark and holds no copy of that shard: a replica when the full node holds one, else a
/// primary. Only while no copy is moving or being copied, so one move runs at a time. Whether a move started.
pub(super) fn evacuate(
    state: &mut ClusterState,
    nodes: &BTreeMap<String, usize>,
    levels: &Levels,
) -> bool {
    let full: Vec<&String> = levels
        .iter()
        .filter(|(node, level)| **level >= Level::High && nodes.contains_key(*node))
        .map(|(node, _)| node)
        .collect();
    let copies = || state.allocation.values().flatten();
    let quiet = copies().all(|copies| {
        copies.moving.is_none()
            && copies
                .replicas
                .iter()
                .all(|node| copies.in_sync.contains(node))
    });
    // A node of 3.15 does not move copies off full disks; while one is a member, no node does.
    if full.is_empty() || !quiet || !state.all_run(SINCE) {
        return false;
    }
    let mut load: BTreeMap<&String, usize> = nodes.keys().map(|node| (node, 0)).collect();
    for node in copies().flat_map(|copies| copies.primary.iter().chain(&copies.replicas)) {
        if let Some(count) = load.get_mut(node) {
            *count += 1;
        }
    }
    let room = |node: &String| levels.get(node).is_none_or(|level| *level < Level::Low);
    let target = |copies: &Copies| {
        load.iter()
            .filter(|(node, _)| {
                room(node)
                    && copies.primary.as_ref() != Some(**node)
                    && !copies.replicas.contains(**node)
            })
            .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
            .map(|(node, _)| (*node).clone())
    };
    let find = |on: &dyn Fn(&Copies, &String) -> bool| {
        full.iter().find_map(|from| {
            copies().enumerate().find_map(|(position, copies)| {
                on(copies, from)
                    .then(|| target(copies))
                    .flatten()
                    .map(|to| (position, (*from).clone(), to))
            })
        })
    };
    let Some((position, from, to)) = find(&|copies, from| copies.replicas.contains(from))
        .or_else(|| find(&|copies, from| copies.primary.as_ref() == Some(from)))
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
