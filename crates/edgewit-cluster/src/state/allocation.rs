//! Where shard copies go (ADR 0022). Runs on every node after each command, so it reads only the state: the result
//! is the same everywhere.
//!
//! - A primary stays on its node. When that node is gone (not live, or removed), the in-sync replica on the live node
//!   with the lowest id takes over and the primary term grows by one; without one the shard waits for its node (red).
//! - A replica on a node that left stays allocated to it, unassigned, while the index's `delayed_timeout` runs
//!   (ADR 0051); a primary there hands over to an in-sync replica and waits as a replica too. When the node is back
//!   in time its copy is caught up; once the timeout passes, or when the node is removed, the copy is dropped and
//!   allocated to another node.
//! - Each missing copy goes to the lightest live data node (the lowest id among equals) that holds no copy of that
//!   shard yet, as OpenSearch's balanced allocator spreads a new index: a node weighs by the copies it holds, and by
//!   those of the same index (ADR 0141). A new replica is not in sync
//!   until its primary has copied every document to it.
//! - Once every shard has all its copies in sync, a node that weighs more than another by the threshold moves a copy
//!   to it (ADR 0024, ADR 0141), a replica before a primary, two moves in the whole cluster at a time, as OpenSearch's
//!   balanced allocator evens out a node that joins later. Settings say what a copy weighs, how many move and when, and
//!   whether primaries are spread apart (ADR 0458). The new copy is copied like a replica; once in sync it takes the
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
//! - A node gets no copy past `total_shards_per_node`, the cluster's or the index's, and one past it has copies moved
//!   off (ADR 0141).
//! - A node that is drained for a deployment gets no primary, and its primaries move off (ADR 0405).
//! - The copies of an index that moves to another tier go there, each primary before its replicas ([`super::tier`]).
//! - The copies that only search are allocated apart ([`super::search`]).
//! - `cluster.routing.allocation.enable` says which copies may be put on a node at all, and
//!   `cluster.routing.rebalance.enable` which may move only to even out counts (ADR 0133); an index may say both for
//!   itself (ADR 0308). While no replica may be
//!   allocated, one on a node that left waits for it however long it is away: no other node could take it.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    ClusterState, Copies, Move,
    awareness::{Placing, Spread},
    disk::Level,
    enable::{Copy, Enable},
    load::Load,
    search, searchable, tier,
};

/// The disk level of each live data node that has one, by node id.
type Levels = BTreeMap<String, Level>;

/// The live data nodes an index may have copies on, by index uuid, when its filters or its kind rule one out; an index
/// without an entry may have them anywhere.
type Fits = BTreeMap<String, BTreeSet<String>>;

/// The version that applies allocation filters (ADR 0057).
const FILTERS_SINCE: (u64, u64) = (3, 18);

/// Whether index `uuid` may have a copy on `node`.
fn fits(allowed: &Fits, uuid: &String, node: &String) -> bool {
    allowed.get(uuid).is_none_or(|nodes| nodes.contains(node))
}

/// Which live data nodes may take which copies: by their disks, the allocation filters and awareness.
pub(super) struct Rules {
    levels: Levels,
    fits: Fits,
    spread: Spread,
    /// The indices searched from a snapshot, by uuid: their copies take no room on the disk but in its cache.
    searchable: BTreeSet<String>,
    /// The nodes that may have no primary, by id.
    drained: BTreeSet<String>,
    /// The host of each member by its id, when two nodes of one may not both hold a copy of a shard.
    hosts: BTreeMap<String, String>,
}

impl Rules {
    fn new(state: &ClusterState, load: &Load) -> Self {
        Self {
            levels: levels(state, load.nodes().count()),
            fits: allowed(state, load),
            spread: Spread::new(state, load.nodes()),
            searchable: state
                .metadata
                .indices
                .iter()
                .filter(|(_, index)| index.searchable)
                .map(|(uuid, _)| uuid.clone())
                .collect(),
            drained: state.drained(),
            hosts: state.hosts(),
        }
    }

    /// Whether the disk of `node` is below level `most`.
    pub(super) fn below(&self, node: &String, most: Level) -> bool {
        self.levels.get(node).is_none_or(|level| *level < most)
    }

    /// Whether the disk of `node`, below level `most`, lets it hold copies of index `uuid`.
    fn has_room(&self, uuid: &String, node: &String, most: Level) -> bool {
        self.searchable.contains(uuid) || self.below(node, most)
    }

    /// Whether `node`, its disk below `most`, may take the copy of `copies`, of index `uuid`, that `placing` puts there.
    fn allow(
        &self,
        uuid: &String,
        copies: &Copies,
        node: &String,
        (most, placing): (Level, Placing<'_>),
    ) -> bool {
        let is_primary = match placing {
            Placing::From(from) => copies.primary.as_ref() == Some(from),
            // Replicas are placed once the primary is.
            Placing::New | Placing::Stays => copies.primary.is_none(),
        };
        !(is_primary && self.drained.contains(node))
            && neighbour(&self.hosts, copies, node).is_none()
            && self.has_room(uuid, node, most)
            && fits(&self.fits, uuid, node)
            && self.spread.allows(uuid, copies, node, placing)
    }
}

/// The node on the host of `node` that holds one of `copies`, when `hosts` are told apart.
pub(super) fn neighbour<'a>(
    hosts: &BTreeMap<String, String>,
    copies: &'a Copies,
    node: &String,
) -> Option<&'a String> {
    let host = hosts.get(node)?;
    copies
        .holders()
        .find(|holder| hosts.get(*holder) == Some(host))
}

impl ClusterState {
    /// The host of each member by its id, when `cluster.routing.allocation.same_shard.host` is on (ADR 0458).
    pub(super) fn hosts(&self) -> BTreeMap<String, String> {
        let by_host = self.balancing().by_host;
        let members = self.members.values().filter(|_| by_host);
        members
            .map(|member| (member.id.clone(), member.host().to_owned()))
            .collect()
    }
}

/// The nodes in `load` each index may use that may not use them all.
fn allowed(state: &ClusterState, load: &Load) -> Fits {
    if !state.all_run(FILTERS_SINCE) {
        return Fits::new();
    }
    let cluster = &state.metadata.filters;
    let members: Vec<_> = load
        .nodes()
        .filter_map(|id| state.members.get(id))
        .collect();
    state
        .metadata
        .indices
        .iter()
        .filter(|(_, index)| {
            !cluster.is_empty()
                || !index.filters.is_empty()
                || !members.iter().all(|member| index.fits(member))
        })
        .map(|(uuid, index)| {
            let nodes = members
                .iter()
                .filter(|member| {
                    index.fits(member) && cluster.allows(member) && index.filters.allows(member)
                })
                .map(|member| member.id.clone())
                .collect();
            (uuid.clone(), nodes)
        })
        .collect()
}

impl ClusterState {
    /// Whether a copy may start to move only to even out what the nodes hold.
    fn may_balance(&self) -> bool {
        if self.has_balancing() {
            self.waits().is_none()
        } else {
            self.is_settled()
        }
    }

    /// Whether every shard has all its copies in sync and none is moving: what the nodes ask before every member
    /// applies the settings (ADR 0458).
    fn is_settled(&self) -> bool {
        self.allocation.iter().all(|(uuid, shards)| {
            let index = self.metadata.indices.get(uuid);
            let wanted = index.map_or(0, |index| {
                usize::try_from(index.replicas).unwrap_or(usize::MAX)
            });
            index.is_some_and(|index| index.search.only)
                || shards.iter().all(|copies| {
                    copies.moving.is_none()
                        && copies.primary.is_some()
                        && copies.replicas.len() == wanted
                        && copies.in_sync.len() == copies.replicas.len()
                })
        })
    }
}

/// Brings the allocation in line with the members, the live set and the metadata.
pub fn allocate(state: &mut ClusterState) {
    let enables = state.enables();
    let enables: BTreeMap<String, Enable> = state
        .metadata
        .indices
        .keys()
        .map(|uuid| (uuid.clone(), enables.of(uuid)))
        .collect();
    let indices = &state.metadata.indices;
    state
        .allocation
        .retain(|uuid, _| indices.contains_key(uuid));
    let live = |node: &String| state.live.contains(node) && state.members.contains_key(node);
    let (left, clock, members) = (&state.left, state.clock, &state.members);
    for (uuid, index) in indices {
        let enable = enables[uuid];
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
            if index.searchable {
                searchable::fail_over(copies, &live);
            }
            if index.search.only {
                search::only_search(copies);
                continue;
            }
            fail_over(
                copies,
                &live,
                &waits,
                members.contains_key(copies.primary.as_deref().unwrap_or("")),
            );
            settle(copies);
            if index.tier.is_some() {
                tier::follow(copies, |node| {
                    members.get(node).is_some_and(|member| index.fits(member))
                });
            }
        }
    }
    let mut load = Load::new(state);
    let rules = Rules::new(state, &load);
    let mut allocation = std::mem::take(&mut state.allocation);
    for (uuid, index) in &state.metadata.indices {
        let enable = enables[uuid];
        let wanted = usize::try_from(index.replicas).unwrap_or(usize::MAX);
        let Some(shards) = allocation.get_mut(uuid) else {
            continue;
        };
        let target = |load: &Load, copies: &Copies, most: Level| {
            load.target(uuid, (copies, true), |node| {
                rules.allow(uuid, copies, node, (most, Placing::New))
                    && state.over_limit(load, uuid, node, true).is_none()
            })
        };
        for copies in shards.iter_mut().filter(|_| !index.search.only) {
            if copies.primary.is_none()
                && enable.allocates(new_or_lost(copies))
                && let Some(node) = target(&load, copies, Level::High)
            {
                load.add(uuid, &node);
                load.add_primary(uuid, &node);
                copies.primary = Some(node);
                copies.term += 1;
            }
            if copies.primary.is_none() {
                continue;
            }
            let waits = state.is_off_tier(uuid, copies);
            remove_surplus(copies, wanted + usize::from(copies.moving.is_some()));
            while !waits && copies.replicas.len() < wanted && enable.allocates(Copy::Replica) {
                let Some(node) = target(&load, copies, Level::Low) else {
                    break;
                };
                load.add(uuid, &node);
                copies.replicas.push(node);
            }
        }
    }
    search::allocate(state, &mut allocation, (&mut load, &rules));
    state.allocation = allocation;
    let load = Load::new(state);
    if evacuate::evacuate(state, &load, &rules) {
        return;
    }
    if load.by_index() {
        balance::balance(state, &load, &rules);
    } else {
        by_count::rebalance(state, &load, &rules, state.enable());
    }
}

/// Leaves `copies` with at most `wanted` replicas.
fn remove_surplus(copies: &mut Copies, wanted: usize) {
    while copies.replicas.len() > wanted {
        // The newest replica goes first; one not yet in sync before one that is.
        let position = copies
            .replicas
            .iter()
            .rposition(|node| !copies.in_sync.contains(node))
            .unwrap_or(copies.replicas.len() - 1);
        let node = copies.replicas.remove(position);
        copies.in_sync.remove(&node);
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
pub(super) fn settle(copies: &mut Copies) {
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

mod balance;
mod by_count;
mod evacuate;

#[cfg(test)]
mod tests;
