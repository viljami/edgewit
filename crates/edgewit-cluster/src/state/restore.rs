//! Primaries that start again from their repositories (ADR 0142), for `_remotestore/_restore`: one whose node is gone
//! goes to another node, and any may take the place of the files its node holds.

use serde::{Deserialize, Serialize};

use super::{ClusterState, Copies};

/// The version that applies [`Restore`].
pub const SINCE: (u64, u64) = (7, 13);

/// The remote-backed indices, by uuid, whose primaries start again: those without a live node, or `all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restore {
    pub indices: Vec<String>,
    pub all: bool,
}

impl ClusterState {
    /// Starts the primaries `restore` names again, each in a new primary term. One whose node is gone is left without
    /// one, for the allocation to choose; the replicas are allocated and copied again.
    pub(super) fn restore(&mut self, restore: &Restore) {
        let live = &self.live;
        for uuid in &restore.indices {
            for copies in self.allocation.get_mut(uuid).into_iter().flatten() {
                let node = copies.primary.take().filter(|node| live.contains(node));
                if node.is_some() && !restore.all {
                    copies.primary = node;
                    continue;
                }
                // A primary without a node gets the next term with its node.
                let next = copies.term + 1;
                *copies = Copies {
                    term: if node.is_some() { next } else { copies.term },
                    primary: node,
                    restored: Some(next),
                    search: std::mem::take(&mut copies.search),
                    ..Copies::default()
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
