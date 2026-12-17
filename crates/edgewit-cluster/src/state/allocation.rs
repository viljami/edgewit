//! Where shard copies go (ADR 0022). Runs on every node after each command, so it reads only the state: the result
//! is the same everywhere.
//!
//! - A primary stays on its node. When that node is gone (not live, or removed), the in-sync replica on the live node
//!   with the lowest id takes over and the primary term grows by one; without one the shard waits for its node (red).
//! - A replica on a node that is gone is dropped; its node gets a new copy when it is back.
//! - Each missing copy goes to the live data node holding the fewest copies (the lowest id among equals) that holds no
//!   copy of that shard yet, as OpenSearch's balanced allocator spreads a new index. A new replica is not in sync
//!   until its primary has copied every document to it.

use std::collections::BTreeMap;

use super::{ClusterState, Copies};

/// Brings the allocation in line with the members, the live set and the metadata.
pub fn allocate(state: &mut ClusterState) {
    let indices = &state.metadata.indices;
    state
        .allocation
        .retain(|uuid, _| indices.contains_key(uuid));
    let live = |node: &String| state.live.contains(node) && state.members.contains_key(node);
    let mut load: BTreeMap<String, usize> = state
        .members
        .values()
        .filter(|member| member.is_data() && state.live.contains(&member.id))
        .map(|member| (member.id.clone(), 0))
        .collect();
    for (uuid, index) in indices {
        let shards = state.allocation.entry(uuid.clone()).or_default();
        shards.resize(
            usize::try_from(index.shards).unwrap_or(usize::MAX),
            Copies::default(),
        );
        for copies in shards.iter_mut() {
            fail_over(
                copies,
                &live,
                state
                    .members
                    .contains_key(copies.primary.as_deref().unwrap_or("")),
            );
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
    for (uuid, index) in indices {
        let wanted = usize::try_from(index.replicas).unwrap_or(usize::MAX);
        let Some(shards) = state.allocation.get_mut(uuid) else {
            continue;
        };
        for copies in shards.iter_mut() {
            if copies.primary.is_none()
                && let Some(node) = least_loaded(&mut load, copies)
            {
                copies.primary = Some(node);
                copies.term += 1;
            }
            if copies.primary.is_none() {
                continue;
            }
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
            while copies.replicas.len() < wanted {
                let Some(node) = least_loaded(&mut load, copies) else {
                    break;
                };
                copies.replicas.push(node);
            }
        }
    }
}

/// Promotes an in-sync replica when the primary's node is gone, and drops the replicas whose node is gone.
fn fail_over(copies: &mut Copies, live: &impl Fn(&String) -> bool, primary_member: bool) {
    let primary_gone = copies.primary.as_ref().is_some_and(|node| !live(node));
    copies.replicas.retain(|node| live(node));
    let replicas = &copies.replicas;
    copies.in_sync.retain(|node| replicas.contains(node));
    if primary_gone && let Some(next) = copies.in_sync.iter().next().cloned() {
        copies.replicas.retain(|node| *node != next);
        copies.in_sync.remove(&next);
        copies.primary = Some(next);
        copies.term += 1;
    } else if copies.primary.is_some() && !primary_member {
        // A removed node's primary without a replica to take over: the shard starts again empty elsewhere.
        copies.primary = None;
    }
}

/// The live data node with the fewest copies that holds none of `copies`, counted as taking one more.
fn least_loaded(load: &mut BTreeMap<String, usize>, copies: &Copies) -> Option<String> {
    let (node, count) = load
        .iter_mut()
        .filter(|(node, _)| {
            copies.primary.as_ref() != Some(*node) && !copies.replicas.contains(node)
        })
        .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)))?;
    *count += 1;
    Some(node.clone())
}

#[cfg(test)]
mod tests;
