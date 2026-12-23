//! `level=awareness_attributes` of `_cluster/health` (ADR 0211): the shards on the nodes of each value of an awareness
//! attribute, such as each zone.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use std::collections::BTreeMap;

use edgewit_cluster::{ClusterState, state::ShardState};
use serde_json::{Map, Value, json};

use super::Health;
use crate::{node::Node, weighted::api::awareness};

/// What the nodes of one value hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    active: u64,
    initializing: u64,
    relocating: u64,
    nodes: u64,
}

/// `awareness_attributes`: each value's shards for the attribute `wanted`, or for each that the cluster settings name.
/// `alone` is the health of a node outside a cluster.
pub(super) fn attributes(
    node: &Node,
    state: Option<&ClusterState>,
    alone: &Health,
    wanted: Option<&str>,
) -> Value {
    let named = awareness(node).attributes;
    let attributes = wanted.map_or(named, |wanted| vec![wanted.to_owned()]);
    let weights = node.weighted.get();
    let shown = attributes.into_iter().map(|attribute| {
        let held = match state {
            Some(state) => of_cluster(state, &attribute),
            None => of_node(node, alone, &attribute),
        };
        let weights = weights.of(&attribute);
        let values = held.into_iter().map(|(value, held)| {
            let shown = json!({
                "active_shards": held.active,
                "initializing_shards": held.initializing,
                "relocating_shards": held.relocating,
                // What OpenSearch shows unless it balances the copies over the values.
                "unassigned_shards": -1,
                "data_nodes": held.nodes,
                "weight": weights.get(&value).copied().unwrap_or(1.0),
            });
            (value, shown)
        });
        let values: Map<String, Value> = values.collect();
        (attribute, Value::Object(values))
    });
    Value::Object(shown.collect())
}

fn of_node(node: &Node, health: &Health, attribute: &str) -> BTreeMap<String, Held> {
    let held = Held {
        active: health.active,
        initializing: health.initializing,
        relocating: 0,
        nodes: 1,
    };
    let value = node.attributes.get(attribute);
    value
        .map(|value| (value.clone(), held))
        .into_iter()
        .collect()
}

fn of_cluster(state: &ClusterState, attribute: &str) -> BTreeMap<String, Held> {
    let mut values: BTreeMap<String, Held> = BTreeMap::new();
    for member in state.live_members().filter(|member| member.is_data()) {
        if let Some(value) = member.attributes.get(attribute) {
            values.entry(value.clone()).or_default().nodes += 1;
        }
    }
    let shards = state.metadata.indices.iter();
    for (uuid, number) in shards.flat_map(|(uuid, index)| (0..index.shards).map(move |n| (uuid, n)))
    {
        let moving = state.copies(uuid, number);
        let from = moving.and_then(|copies| Some(&copies.moving.as_ref()?.from));
        for copy in state.listed(uuid, number) {
            let (ShardState::Started(member) | ShardState::Initializing(member)) = copy.state
            else {
                continue;
            };
            let value = member.attributes.get(attribute);
            let Some(held) = value.and_then(|value| values.get_mut(value)) else {
                continue;
            };
            match copy.state {
                ShardState::Initializing(_) => held.initializing += 1,
                _ if Some(&member.id) == from => held.relocating += 1,
                _ => held.active += 1,
            }
        }
    }
    values
}

#[cfg(test)]
mod tests;
