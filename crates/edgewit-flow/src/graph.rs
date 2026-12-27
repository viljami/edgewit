//! The order in which the nodes of a workflow come.

use std::collections::{BTreeSet, HashMap, VecDeque};

use crate::{
    Refusal,
    workflow::{Edge, Node, Workflow},
};

fn joined(edges: &[&Edge]) -> String {
    let edges: Vec<String> = edges
        .iter()
        .map(|edge| format!("{}->{}", edge.source, edge.dest))
        .collect();
    edges.join(", ")
}

/// The nodes, each after all that have an edge to it, and otherwise as they are written.
///
/// # Errors
///
/// Two nodes have one id, an edge leads nowhere, or there is no such order.
pub fn sort(workflow: &Workflow) -> Result<Vec<&Node>, Refusal> {
    let mut nodes = HashMap::new();
    for node in &workflow.nodes {
        if nodes.insert(node.id.as_str(), node).is_some() {
            return Err(Refusal::bad(format!("Duplicate node id {}.", node.id)));
        }
    }
    for Edge { source, dest } in &workflow.edges {
        let wrong = if !nodes.contains_key(source.as_str()) {
            format!("Edge source {source} does not correspond to a node.")
        } else if !nodes.contains_key(dest.as_str()) {
            format!("Edge destination {dest} does not correspond to a node.")
        } else if source == dest {
            format!("Edge connects node {source} to itself.")
        } else {
            continue;
        };
        return Err(Refusal::bad(wrong));
    }
    let mut left: Vec<&Edge> = workflow.edges.iter().collect();
    let waiting: BTreeSet<&str> = left.iter().map(|edge| edge.dest.as_str()).collect();
    let first = workflow.nodes.iter();
    let mut ready: VecDeque<&Node> = first
        .filter(|node| !waiting.contains(node.id.as_str()))
        .collect();
    if ready.is_empty() {
        return Err(Refusal::bad(
            "No start node detected: all nodes have a predecessor.",
        ));
    }
    let mut sorted = Vec::new();
    while let Some(node) = ready.pop_front() {
        sorted.push(node);
        let (out, rest): (Vec<_>, Vec<_>) =
            left.into_iter().partition(|edge| edge.source == node.id);
        left = rest;
        let mut reached = BTreeSet::new();
        for edge in out {
            let is_free = left.iter().all(|other| other.dest != edge.dest);
            if is_free && reached.insert(&edge.dest) {
                ready.push_back(nodes[edge.dest.as_str()]);
            }
        }
    }
    if left.is_empty() {
        return Ok(sorted);
    }
    Err(Refusal::bad(format!("Cycle detected: [{}]", joined(&left))))
}

#[cfg(test)]
mod tests;
