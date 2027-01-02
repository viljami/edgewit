//! Index tiers (ADR 0517): a remote-backed index moves to the nodes with the `warm` role and back to those with `data`.
//! The primary of each shard moves first, as a copy moves off a full disk. Once it is there, the replicas that are not
//! are dropped and start again beside it: every acknowledged write is in the index's repositories, and a tier with a
//! single node can hold the index, its replicas unassigned.

use serde::{Deserialize, Serialize};

use super::{ClusterState, Copies, Move, allocation::settle};

/// The version that applies this.
pub const SINCE: (u64, u64) = (39, 3);

/// The nodes an index is moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Those with the `data` role.
    Hot,
    /// Those with the `warm` role.
    Warm,
}

/// A copy of shard `shard` that is on its way to the node `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocation {
    pub shard: u32,
    pub to: String,
}

/// How far an index is with moving to its tier, in copies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub succeeded: usize,
    pub running: Vec<Relocation>,
    /// Those still to go, and those that no node of the tier can take.
    pub pending: usize,
    /// Whether nothing is left to move: every primary is on the tier, and every replica that has a node holds what its
    /// primary does.
    pub is_done: bool,
}

/// Brings `copies` in line with a tier whose nodes are `on_tier`: a move to another tier stops, a replica on the tier
/// takes over from a primary that is not, and the replicas elsewhere go once the primary is there.
pub(super) fn follow(copies: &mut Copies, on_tier: impl Fn(&String) -> bool) {
    if let Some(moving) = copies.moving.take_if(|moving| !on_tier(&moving.to)) {
        copies.replicas.retain(|node| *node != moving.to);
    }
    let Some(primary) = copies.primary.clone().filter(|_| copies.moving.is_none()) else {
        return;
    };
    if !on_tier(&primary) {
        let Some(to) = copies.in_sync.iter().find(|node| on_tier(node)).cloned() else {
            return;
        };
        copies.moving = Some(Move { from: primary, to });
        settle(copies);
    }
    copies.replicas.retain(&on_tier);
    copies.in_sync.retain(on_tier);
}

impl ClusterState {
    /// Whether the primary of `copies`, of index `uuid`, has yet to move to the index's tier: its replicas wait.
    pub(super) fn is_off_tier(&self, uuid: &str, copies: &Copies) -> bool {
        let Some(index) = self.metadata.indices.get(uuid) else {
            return false;
        };
        let primary = copies.primary.as_ref();
        index.tier.is_some()
            && primary
                .and_then(|node| self.members.get(node))
                .is_some_and(|member| !index.fits(member))
    }

    /// How far index `uuid` is with moving to its tier.
    #[must_use]
    pub fn tiering(&self, uuid: &str) -> Option<Progress> {
        let index = self.metadata.indices.get(uuid)?;
        let mut progress = Progress {
            is_done: true,
            ..Progress::default()
        };
        if index.search.only {
            return Some(progress);
        }
        let wanted = 1 + usize::try_from(index.replicas).unwrap_or(0);
        for (copies, shard) in self.allocation.get(uuid)?.iter().zip(0_u32..) {
            let is_there = |node: &String| {
                self.live.contains(node)
                    && self
                        .members
                        .get(node)
                        .is_some_and(|member| index.fits(member))
            };
            let moving = copies.moving.as_ref().map(|moving| &moving.to);
            let coming = copies.replicas.iter().filter(|node| {
                is_there(node) && !copies.in_sync.contains(*node) || Some(*node) == moving
            });
            let coming: Vec<Relocation> = coming
                .map(|to| Relocation {
                    shard,
                    to: to.clone(),
                })
                .collect();
            let has_primary = copies.primary.as_ref().is_some_and(is_there);
            let in_sync = copies.in_sync.iter().filter(|node| is_there(node)).count();
            let succeeded = usize::from(has_primary) + in_sync;
            progress.is_done &=
                has_primary && coming.is_empty() && in_sync == copies.replicas.len();
            progress.pending += wanted.saturating_sub(succeeded + coming.len());
            progress.succeeded += succeeded;
            progress.running.extend(coming);
        }
        Some(progress)
    }
}

#[cfg(test)]
mod tests;
