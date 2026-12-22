//! Where shard copies go (ADR 0022). Runs on every node after each command, so it reads only the state: the result
//! is the same everywhere.
//!
//! - A primary stays on its node. When that node is gone (not live, or removed), the in-sync replica on the live node
//!   with the lowest id takes over and the primary term grows by one; without one the shard waits for its node (red).
//! - A replica on a node that left stays allocated to it, unassigned, while the index's `delayed_timeout` runs
//!   (ADR 0051); a primary there hands over to an in-sync replica and waits as a replica too. When the node is back
//!   in time its copy is caught up; once the timeout passes, or when the node is removed, the copy is dropped and
//!   allocated to another node.
//! - Each missing copy goes to the live data node holding the fewest copies (the lowest id among equals) that holds no
//!   copy of that shard yet, as OpenSearch's balanced allocator spreads a new index. A new replica is not in sync
//!   until its primary has copied every document to it.
//! - Once every shard has all its copies in sync, a node that holds at least two copies more than another moves one
//!   to it (ADR 0024), a replica before a primary, one move in the whole cluster at a time, as OpenSearch's balanced
//!   allocator evens out a node that joins later. The new copy is copied like a replica; once in sync it takes the
//!   old one's place. A moved primary hands over with a new primary term, and its other replicas are copied again
//!   from the new primary, so none keeps a write the new primary never had.
//! - A node whose disk is above the low watermark gets no new replica and no copy moved to it; above the high
//!   watermark, not even a new primary (ADR 0054). A new primary may go above the low one, as in OpenSearch, since
//!   it starts empty.
//! - A node past the high watermark has its copies moved off, one at a time, to nodes below the low watermark, before
//!   any move that only evens out counts (ADR 0055).
//! - A copy goes only to a node that passes the cluster's and its index's allocation filters, and moves off a node
//!   that no longer does, as a copy on a full disk does (ADR 0057).
//! - With awareness attributes set, a copy goes only to a node that has them, and no value of an attribute holds
//!   more than its share of a shard's copies; a copy past its value's share moves off (ADR 0058).
//! - `cluster.routing.allocation.enable` says which copies may be put on a node at all, and
//!   `cluster.routing.rebalance.enable` which may move only to even out counts (ADR 0133). While no replica may be
//!   allocated, one on a node that left waits for it however long it is away: no other node could take it.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    ClusterState, Copies, Move,
    awareness::{Placing, Spread},
    disk::Level,
    enable::{Copy, Enable},
};

/// The disk level of each live data node that has one, by node id.
type Levels = BTreeMap<String, Level>;

/// The live data nodes each index with filters may have copies on, by index uuid; an index without filters, or
/// before every member applies them, may have them anywhere.
type Fits = BTreeMap<String, BTreeSet<String>>;

/// The version that applies allocation filters (ADR 0057).
const FILTERS_SINCE: (u64, u64) = (3, 18);

/// Whether index `uuid` may have a copy on `node`.
fn fits(allowed: &Fits, uuid: &String, node: &String) -> bool {
    allowed.get(uuid).is_none_or(|nodes| nodes.contains(node))
}

/// The nodes in `load` each index with filters may use.
fn allowed(state: &ClusterState, load: &BTreeMap<String, usize>) -> Fits {
    if !state.all_run(FILTERS_SINCE) {
        return Fits::new();
    }
    let cluster = &state.metadata.filters;
    state
        .metadata
        .indices
        .iter()
        .filter(|(_, index)| !cluster.is_empty() || !index.filters.is_empty())
        .map(|(uuid, index)| {
            let nodes = load
                .keys()
                .filter(|node| {
                    state.members.get(*node).is_some_and(|member| {
                        cluster.allows(member) && index.filters.allows(member)
                    })
                })
                .cloned()
                .collect();
            (uuid.clone(), nodes)
        })
        .collect()
}

/// Brings the allocation in line with the members, the live set and the metadata.
pub fn allocate(state: &mut ClusterState) {
    let enable = state.enable();
    let indices = &state.metadata.indices;
    state
        .allocation
        .retain(|uuid, _| indices.contains_key(uuid));
    let live = |node: &String| state.live.contains(node) && state.members.contains_key(node);
    let (left, clock, members) = (&state.left, state.clock, &state.members);
    let mut load: BTreeMap<String, usize> = state
        .members
        .values()
        .filter(|member| member.is_data() && state.live.contains(&member.id))
        .map(|member| (member.id.clone(), 0))
        .collect();
    for (uuid, index) in indices {
        let waits = |node: &String| {
            members.contains_key(node)
                && left.get(node).is_some_and(|at| {
                    clock < at.saturating_add(index.delayed_ms) || !enable.allocates(Copy::Replica)
                })
        };
        let shards = state.allocation.entry(uuid.clone()).or_default();
        shards.resize(
            usize::try_from(index.shards).unwrap_or(usize::MAX),
            Copies::default(),
        );
        for copies in shards.iter_mut() {
            fail_over(
                copies,
                &live,
                &waits,
                members.contains_key(copies.primary.as_deref().unwrap_or("")),
            );
            settle(copies);
        }
    }
    for node in state
        .allocation
        .values()
        .flatten()
        .flat_map(|copies| copies.primary.iter().chain(&copies.replicas))
    {
        if let Some(count) = load.get_mut(node) {
            *count += 1;
        }
    }
    let levels = levels(state, load.len());
    let fit = allowed(state, &load);
    let spread = Spread::new(state, load.keys());
    let below = |most: Level| {
        let levels = &levels;
        move |node: &String| levels.get(node).is_none_or(|level| *level < most)
    };
    for (uuid, index) in indices {
        let wanted = usize::try_from(index.replicas).unwrap_or(usize::MAX);
        let Some(shards) = state.allocation.get_mut(uuid) else {
            continue;
        };
        let takes = |most: Level| {
            let (below, fit, spread) = (below(most), &fit, &spread);
            move |copies: &Copies, node: &String| {
                below(node)
                    && fits(fit, uuid, node)
                    && spread.allows(uuid, copies, node, Placing::New)
            }
        };
        for copies in shards.iter_mut() {
            if copies.primary.is_none()
                && enable.allocates(new_or_lost(copies))
                && let Some(node) = least_loaded(&mut load, copies, takes(Level::High))
            {
                copies.primary = Some(node);
                copies.term += 1;
            }
            if copies.primary.is_none() {
                continue;
            }
            let wanted_here = wanted + usize::from(copies.moving.is_some());
            while copies.replicas.len() > wanted_here {
                // The newest replica goes first; one not yet in sync before one that is.
                let position = copies
                    .replicas
                    .iter()
                    .rposition(|node| !copies.in_sync.contains(node))
                    .unwrap_or(copies.replicas.len() - 1);
                let node = copies.replicas.remove(position);
                copies.in_sync.remove(&node);
            }
            while copies.replicas.len() < wanted && enable.allocates(Copy::Replica) {
                let Some(node) = least_loaded(&mut load, copies, takes(Level::Low)) else {
                    break;
                };
                copies.replicas.push(node);
            }
        }
    }
    if !evacuate::evacuate(state, &load, &levels, &fit, &spread) {
        rebalance(state, &load, &below(Level::Low), &fit, &spread, enable);
    }
}

/// What an unassigned primary is: a new one, or one whose node was removed.
fn new_or_lost(copies: &Copies) -> Copy {
    if copies.term == 0 {
        Copy::NewPrimary
    } else {
        Copy::Primary
    }
}

/// The disk level of each live data node, of `data` such nodes, that has one (ADR 0054).
fn levels(state: &ClusterState, data: usize) -> Levels {
    state
        .metadata
        .disk
        .levels(&state.disk, data)
        .into_iter()
        .map(|(node, level)| (node.clone(), level))
        .collect()
}

/// Ends the move of `copies` once its new copy is in sync, or drops it when either node is gone; the new copy then
/// stays an ordinary replica, kept when one is wanted.
fn settle(copies: &mut Copies) {
    let Some(Move { from, to }) = copies.moving.clone() else {
        return;
    };
    let holds =
        |node: &String| copies.primary.as_ref() == Some(node) || copies.replicas.contains(node);
    if !holds(&from) || !copies.replicas.contains(&to) {
        copies.moving = None;
        return;
    }
    if !copies.in_sync.contains(&to) {
        return;
    }
    copies.replicas.retain(|node| *node != to);
    if copies.primary.as_ref() == Some(&from) {
        copies.primary = Some(to);
        copies.term += 1;
        copies.in_sync.clear();
    } else if let Some(slot) = copies.replicas.iter_mut().find(|node| **node == from) {
        *slot = to;
        copies.in_sync.remove(&from);
    }
    copies.moving = None;
}

/// Starts one move from a node with the most copies to the one with the fewest, when they differ by two or more
/// and no shard is moving or missing a copy: a replica when such a node holds one, else a primary.
fn rebalance(
    state: &mut ClusterState,
    load: &BTreeMap<String, usize>,
    takes: &impl Fn(&String) -> bool,
    allowed: &Fits,
    spread: &Spread,
    enable: Enable,
) {
    let indices = &state.metadata.indices;
    let settled = state.allocation.iter().all(|(uuid, shards)| {
        let wanted = indices.get(uuid).map_or(0, |index| {
            usize::try_from(index.replicas).unwrap_or(usize::MAX)
        });
        shards.iter().all(|copies| {
            copies.moving.is_none()
                && copies.primary.is_some()
                && copies.replicas.len() == wanted
                && copies.in_sync.len() == copies.replicas.len()
        })
    });
    if !settled {
        return;
    }
    let mut load: BTreeMap<&String, usize> = load.keys().map(|node| (node, 0)).collect();
    for node in state
        .allocation
        .values()
        .flatten()
        .flat_map(|copies| copies.primary.iter().chain(&copies.replicas))
    {
        if let Some(count) = load.get_mut(node) {
            *count += 1;
        }
    }
    let Some(most) = load.values().max().copied() else {
        return;
    };
    let Some((to, fewest)) = load
        .iter()
        .filter(|(node, _)| takes(node))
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
            && fits(allowed, uuid, to)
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
                        && spread.allows(uuid, copies, to, Placing::From(from))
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

/// Promotes an in-sync replica when the primary's node is gone, and drops the replicas whose node is gone and no
/// longer `waits` for. A copy on a node that is not live is never in sync: it misses the writes made while away.
fn fail_over(
    copies: &mut Copies,
    live: &impl Fn(&String) -> bool,
    waits: &impl Fn(&String) -> bool,
    primary_member: bool,
) {
    let primary_gone = copies.primary.as_ref().is_some_and(|node| !live(node));
    copies.replicas.retain(|node| live(node) || waits(node));
    let replicas = &copies.replicas;
    copies
        .in_sync
        .retain(|node| replicas.contains(node) && live(node));
    if primary_gone && let Some(next) = copies.in_sync.iter().next().cloned() {
        copies.replicas.retain(|node| *node != next);
        // The old primary's last writes may have reached some replicas and not the new primary, which reuses their
        // `_seq_no`s: every other replica is brought in line with the new primary before it counts again.
        copies.in_sync.clear();
        let old = copies.primary.replace(next);
        copies.term += 1;
        if let Some(old) = old.filter(|old| waits(old)) {
            copies.replicas.push(old);
        }
    } else if copies.primary.is_some() && !primary_member {
        // A removed node's primary without a replica to take over: the shard starts again empty elsewhere.
        copies.primary = None;
    }
}

/// The live data node with the fewest copies that holds none of `copies` and `takes` one of them, counted as taking
/// one more.
fn least_loaded(
    load: &mut BTreeMap<String, usize>,
    copies: &Copies,
    takes: impl Fn(&Copies, &String) -> bool,
) -> Option<String> {
    let (node, count) = load
        .iter_mut()
        .filter(|(node, _)| {
            copies.primary.as_ref() != Some(*node)
                && !copies.replicas.contains(node)
                && takes(copies, node)
        })
        .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)))?;
    *count += 1;
    Some(node.clone())
}

mod evacuate;

#[cfg(test)]
mod tests;
