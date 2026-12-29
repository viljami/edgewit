//! Moving copies to even out how many each node holds, as releases before 7.9 do (ADR 0024). While one is a member,
//! every node does it this way: all must allocate alike.

use std::collections::BTreeMap;

use super::{Move, Rules, fits};
use crate::state::{
    ClusterState, Copies, awareness::Placing, disk::Level, enable::Enable, load::Load,
};

/// Starts one move from a node with the most copies to the one with the fewest, when they differ by two or more
/// and no shard is moving or missing a copy: a replica when such a node holds one, else a primary.
pub(super) fn rebalance(state: &mut ClusterState, load: &Load, rules: &Rules, enable: Enable) {
    if !state.may_balance() {
        return;
    }
    let load: BTreeMap<&String, usize> =
        load.nodes().map(|node| (node, load.total(node))).collect();
    let Some(most) = load.values().max().copied() else {
        return;
    };
    let Some((to, fewest)) = load
        .iter()
        .filter(|(node, _)| rules.below(node, Level::Low))
        .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
    else {
        return;
    };
    if most - fewest < 2 {
        return;
    }
    let to: &String = to;
    let heavy: Vec<&String> = load
        .iter()
        .filter(|(_, count)| **count == most)
        .map(|(node, _)| *node)
        .collect();
    let free = |uuid: &String, copies: &Copies| {
        copies.primary.as_ref() != Some(to)
            && !copies.replicas.contains(to)
            && fits(&rules.fits, uuid, to)
    };
    let find = |on: &dyn Fn(&Copies, &String) -> bool| {
        heavy.iter().find_map(|from| {
            let position = state
                .allocation
                .iter()
                .flat_map(|(uuid, shards)| shards.iter().map(move |copies| (uuid, copies)))
                .position(|(uuid, copies)| {
                    free(uuid, copies)
                        && on(copies, from)
                        && rules.spread.allows(uuid, copies, to, Placing::From(from))
                })?;
            Some((position, *from))
        })
    };
    let Some((position, from)) =
        find(&|copies, from| enable.rebalances(false) && copies.replicas.contains(from)).or_else(
            || {
                find(&|copies, from| {
                    enable.rebalances(true) && copies.primary.as_ref() == Some(from)
                })
            },
        )
    else {
        return;
    };
    let (from, to) = (from.clone(), to.clone());
    if let Some(copies) = state.allocation.values_mut().flatten().nth(position) {
        copies.replicas.push(to.clone());
        copies.moving = Some(Move { from, to });
    }
}
