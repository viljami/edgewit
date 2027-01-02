//! Indices searched from a snapshot (ADR 0143): their copies go to the nodes with the `warm` role, those of other indices
//! to the nodes with the `data` role. No copy holds data of its own, so a shard whose node is gone starts again on any
//! other warm node.

use super::{ClusterState, Copies, IndexShards, Member, search, tier::Tier};

/// The version that applies this.
pub const SINCE: (u64, u64) = (7, 13);

impl ClusterState {
    /// Whether `member` is live and may hold shards, of one kind of index at least. Before every member applies this, a
    /// node without the `data` role holds none.
    #[must_use]
    pub(super) fn is_holder(&self, member: &Member) -> bool {
        (member.has("data")
            || member.is_warm() && self.all_have(SINCE)
            || member.is_search() && self.has_search_copies())
            && self.live.contains(&member.id)
    }

    /// Whether the cluster can search a snapshot: every member knows how, and one that is live has the role.
    #[must_use]
    pub fn searches_snapshots(&self) -> bool {
        self.all_have(SINCE) && self.live_members().any(Member::is_warm)
    }
}

impl IndexShards {
    /// Whether its copies belong on the nodes with the `warm` role: it is searched from a snapshot, or was moved there
    /// (ADR 0517).
    fn is_warm(&self) -> bool {
        self.searchable || self.tier == Some(Tier::Warm)
    }

    /// Whether the roles of `member` let it hold copies of this index.
    #[must_use]
    pub fn fits(&self, member: &Member) -> bool {
        if self.is_warm() {
            member.is_warm()
        } else {
            member.has("data")
        }
    }

    /// The decider that keeps the ordinary copies of this index off `member`, and why, in OpenSearch's words.
    pub(super) fn misfit(&self, member: &Member) -> Option<(&'static str, String)> {
        if member.is_search() && !self.fits(member) {
            return Some(search::incompatible(member));
        }
        let pool = |warm: bool| if warm { "REMOTE_CAPABLE" } else { "LOCAL_ONLY" };
        (!self.fits(member)).then(|| {
            let why = format!(
                "Routing pools are incompatible. Shard pool: [{}], node pool: [{}]",
                pool(self.is_warm()),
                pool(member.is_warm())
            );
            ("target_pool", why)
        })
    }
}

/// Hands the primary of `copies`, whose node is gone, to a replica on a `live` node, in sync or not; without one, the
/// shard has none until it is allocated again.
pub(super) fn fail_over(copies: &mut Copies, live: &impl Fn(&String) -> bool) {
    if copies.primary.as_ref().is_none_or(live) {
        return;
    }
    copies.primary = copies.replicas.iter().find(|node| live(node)).cloned();
    if let Some(next) = &copies.primary {
        copies.replicas.retain(|node| node != next);
        copies.term += 1;
    }
    copies.in_sync.clear();
}

#[cfg(test)]
mod tests;
