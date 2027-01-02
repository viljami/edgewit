//! Moving copies off nodes they may no longer stay on: a disk past the high watermark (ADR 0055), or a node the
//! allocation filters now rule out for the index (ADR 0057), one that is drained and has the primary (ADR 0405), a node whose awareness value holds more than its share
//! of the shard's copies (ADR 0058), or one that holds more copies than its limit (ADR 0141), as OpenSearch's deciders say a shard cannot remain.

use super::{Move, Rules, fits};
use crate::state::{
    ClusterState, Copies,
    awareness::Placing,
    balancing::First,
    copying::{self, Copying},
    disk::Level,
    enable::Copy,
    load::Load,
};

/// The version that moves copies off full disks.
const SINCE: (u64, u64) = (3, 16);

/// Starts the moves of copies that may not stay on their nodes, as many as may be on their way at once (ADR 0482); one at
/// a time while an older node is a member. Whether a copy that had to move does.
pub(super) fn evacuate(state: &mut ClusterState, load: &Load, rules: &Rules) -> bool {
    // A node of 3.15 does not move copies off full disks; while one is a member, no node does.
    if !state.all_run(SINCE) {
        return false;
    }
    if !state.all_have(copying::SINCE) {
        let copies = state.allocation.values().flatten();
        let mut copies =
            copies.map(|copies| copies.moving.is_none() && copies.behind().next().is_none());
        return copies.all(|is_still| is_still) && start(state, load, rules, |_, _| true).is_some();
    }
    let mut copying = Copying::of(state);
    let (mut load, mut moves) = (load.clone(), false);
    while let Some((copies, to)) = start(state, &load, rules, |copies, node| {
        copying.has_room(copies, node)
    }) {
        copying.start(&copies, &to);
        load = Load::new(state);
        moves = true;
    }
    moves
}

/// Starts one move of a copy that may not stay on its node to the lightest live data node that has `room` for it, is
/// below the low watermark, passes the index's filters and awareness, and holds no copy of that shard: a replica
/// before a primary, unless `cluster.routing.allocation.shard_movement_strategy` says otherwise (ADR 0458).
/// The replicas of an index that moves to another tier wait for their primary.
/// Only copies that the cluster's or the index's `routing.allocation.enable` allows (ADR 0133, 0308), and of a shard whose copies are all in sync. The shard's copies before the move, and where to.
fn start(
    state: &mut ClusterState,
    load: &Load,
    rules: &Rules,
    room: impl Fn(&Copies, &str) -> bool,
) -> Option<(Copies, String)> {
    let copies = || {
        state
            .allocation
            .iter()
            .flat_map(|(uuid, shards)| shards.iter().map(move |copies| (uuid, copies)))
    };
    let leaves = |uuid: &String, copies: &Copies, node: &String| {
        load.has(node)
            && (copies.primary.as_ref() == Some(node) && rules.drained.contains(node)
                || !rules.has_room(uuid, node, Level::High)
                || !fits(&rules.fits, uuid, node)
                || !rules.spread.allows(uuid, copies, node, Placing::Stays)
                || state.over_limit(load, uuid, node, false).is_some())
    };
    let target = |uuid: &String, copies: &Copies, from: &String| {
        load.target(uuid, (copies, false), |node| {
            room(copies, node)
                && rules.allow(uuid, copies, node, (Level::Low, Placing::From(from)))
                && state.over_limit(load, uuid, node, true).is_none()
        })
    };
    let enables = state.enables();
    let find = |copy: Copy, on: &dyn Fn(&Copies) -> Vec<&String>| {
        copies().enumerate().find_map(|(position, (uuid, copies))| {
            let is_still = copies.moving.is_none() && copies.behind().next().is_none();
            let waits = copy == Copy::Replica && state.is_off_tier(uuid, copies);
            if !is_still || waits || !enables.of(uuid).allocates(copy) {
                return None;
            }
            on(copies)
                .into_iter()
                .find(|node| leaves(uuid, copies, node))
                .and_then(|from| Some((position, from.clone(), target(uuid, copies, from)?)))
        })
    };
    let replica = || find(Copy::Replica, &|copies| copies.replicas.iter().collect());
    let primary = || find(Copy::Primary, &|copies| copies.primary.iter().collect());
    let found = if state.balancing().first == First::Primary {
        primary().or_else(replica)
    } else {
        replica().or_else(primary)
    };
    let (position, from, to) = found?;
    let copies = state.allocation.values_mut().flatten().nth(position)?;
    let before = copies.clone();
    copies.replicas.push(to.clone());
    copies.moving = Some(Move {
        from,
        to: to.clone(),
    });
    Some((before, to))
}

#[cfg(test)]
mod tests;
