//! The nodes of a cluster keep their indices in the same repositories (ADR 0142): any of them may hold any shard.

use std::collections::BTreeMap;

use edgewit_cluster::{ClusterState, Member};

const PREFIX: &str = "remote_store.";

/// The attributes of `member` that say where it keeps its indices.
fn storage(member: &Member) -> BTreeMap<&String, &String> {
    let attributes = member.attributes.iter();
    attributes
        .filter(|(name, _)| name.starts_with(PREFIX))
        .collect()
}

/// Refuses `joining`, a node that keeps its indices elsewhere than `existing`, a node of the cluster.
///
/// # Errors
///
/// OpenSearch's reason.
pub fn check(joining: &Member, existing: &Member) -> Result<(), String> {
    let (theirs, ours) = (storage(joining), storage(existing));
    let name = &joining.name;
    match (theirs.is_empty(), ours.is_empty()) {
        _ if theirs == ours => Ok(()),
        (false, true) => Err(format!(
            "a remote store node [{name}] is trying to join a non remote store cluster"
        )),
        (true, false) => Err(format!(
            "a non remote store node [{name}] is trying to join a remote store cluster"
        )),
        _ => Err(format!(
            "a remote store node [{name}] is trying to join a remote store cluster with incompatible node attributes in \
             comparison with existing node [{}]",
            existing.name
        )),
    }
}

/// Refuses a remote-backed index while a member of `state` keeps its indices elsewhere than `local`, or does not know
/// remote-backed indices.
///
/// # Errors
///
/// Which node it is.
pub fn check_all(state: &ClusterState, local: &Member) -> Result<(), String> {
    if !state.all_have(edgewit_cluster::state::restore::SINCE) {
        return Err("every node must run the same version for remote-backed indices".to_owned());
    }
    let mut members = state.members.values();
    members.try_for_each(|member| check(member, local))
}

#[cfg(test)]
mod tests;
