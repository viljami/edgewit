//! Whether the cluster can still decide after some of its voters stop voting (ADR 0022, ADR 0212). A change of the voters
//! needs most of the old ones and most of the new ones, so one that leaves too few of them here never ends, and nothing
//! else in the cluster state could change until a node comes back.

use std::collections::BTreeSet;

use edgewit_cluster::{ClusterState, openraft::async_runtime::WatchReceiver};

use super::Cluster;

/// Why voters may not go.
pub const TOO_FEW: &str =
    "most of the cluster-manager-eligible nodes that would be left to vote have to be here";

/// The nodes that vote, by Raft id.
#[must_use]
pub fn voting(cluster: &Cluster) -> BTreeSet<u64> {
    let metrics = cluster.raft.metrics();
    let voters = metrics.borrow_watched();
    voters.membership_config.voter_ids().collect()
}

/// Whether most of `voting` without `going` are live.
#[must_use]
pub fn stays(state: &ClusterState, voting: &BTreeSet<u64>, going: &BTreeSet<u64>) -> bool {
    let live: BTreeSet<u64> = state.live_members().map(|member| member.raft_id).collect();
    let left: BTreeSet<u64> = voting.difference(going).copied().collect();
    left.intersection(&live).count() * 2 > left.len()
}

#[cfg(test)]
mod tests;
