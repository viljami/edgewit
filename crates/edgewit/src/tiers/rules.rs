//! Whether an index may move to another tier, as OpenSearch's tiering validator says.

use edgewit_cluster::{
    ClusterState, Member,
    state::{
        ShardState,
        tier::{SINCE, Tier},
    },
};
use edgewit_core::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    settings::tiering::State,
};

use super::of;
use crate::{cluster_settings::Store, error::OpenSearchError};

/// How many indices may move to the warm nodes at once, and back.
pub const TO_WARM: &str = "cluster.tiering.max_concurrent_hot_to_warm_requests";
pub const TO_HOT: &str = "cluster.tiering.max_concurrent_warm_to_hot_requests";

/// An index `meta` that is to move to another tier, in the cluster `state` that holds `indices`.
#[derive(Debug, Clone, Copy)]
pub struct Move<'a> {
    pub meta: &'a IndexMeta,
    pub to: Tier,
    pub state: &'a ClusterState,
    pub indices: &'a [IndexMeta],
}

fn refused(reason: String) -> OpenSearchError {
    OpenSearchError::illegal_argument(reason)
}

impl Move<'_> {
    /// The state the index has to be in, and the one it goes to.
    fn states(&self) -> (State, State) {
        let moving = State::moving(self.to == Tier::Warm);
        (moving.source(), moving.target())
    }

    /// The live nodes of the tier it goes to.
    fn nodes(&self) -> impl Iterator<Item = &Member> {
        let to = self.to;
        self.state.live_members().filter(move |member| match to {
            Tier::Warm => member.is_warm(),
            Tier::Hot => member.roles.iter().any(|role| role == "data"),
        })
    }

    /// The indices that are on the same way.
    fn beside(&self) -> impl Iterator<Item = &IndexMeta> {
        self.indices
            .iter()
            .filter(|meta| meta.settings.tier().is_moving() && of(&meta.settings) == Some(self.to))
    }

    /// Checks the index and the cluster with its `settings`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for the first thing that is wrong, in its order.
    pub fn check(&self, settings: &Store) -> Result<(), OpenSearchError> {
        let name = &self.meta.name;
        let (from, to) = self.states();
        if !self.state.all_have(SINCE) {
            return Err(refused(format!(
                "index [{name}] cannot move to another tier until every node of the cluster runs a version of Edgewit \
                 that knows tiers"
            )));
        }
        if self.to == Tier::Warm && self.nodes().next().is_none() {
            return Err(refused(format!(
                "Rejecting tiering request for index [{name}] because there are no nodes found with the warm role"
            )));
        }
        if self.meta.settings.remote_store.is_none() {
            return Err(refused(format!(
                "Rejecting tiering request because index [{name}] does not have remote store enabled"
            )));
        }
        let is = self.meta.settings.tier();
        if is != from {
            return Err(refused(format!(
                "Cannot migrate index [{name}] to {to} tier: index is currently in [{is}] tier. Index must be in \
                 {from} tier to perform this migration.",
                to = to.name(),
                is = is.name(),
                from = from.name(),
            )));
        }
        if self.is_red() {
            return Err(refused(format!(
                "Rejecting tiering request because index [{name}] is in RED status and cannot be migrated to [{}]",
                to.name()
            )));
        }
        let setting = match self.to {
            Tier::Warm => TO_WARM,
            Tier::Hot => TO_HOT,
        };
        let most = settings.value(setting).parse().unwrap_or(usize::MAX);
        if self.beside().count() >= most {
            let moving = State::moving(self.to == Tier::Warm).name();
            return Err(IndexError::of(
                ErrorKind::RejectedExecutionException,
                format!(
                    "Rejecting tiering request for index [{name}] because there are too many in-flight tiering \
                     requests of type [{moving}]"
                ),
            )
            .into());
        }
        Ok(())
    }

    /// Whether a shard of the index has no primary. One with only the copies that search needs none.
    fn is_red(&self) -> bool {
        let settings = &self.meta.settings;
        !settings.blocks.is_search_only()
            && (0..settings.number_of_shards)
                .any(|shard| self.state.shard(&self.meta.uuid, shard) == ShardState::Unassigned)
    }

    /// Whether the sizes of the shards count: the disks of the tier are known, and watched.
    #[must_use]
    pub fn may_lack_room(&self) -> bool {
        self.state.metadata.disk.enabled
            && self
                .nodes()
                .all(|node| self.state.disk.contains_key(&node.id))
    }

    /// Checks that the nodes of the tier have room, below the low watermark, for the index and those on the same way.
    /// `size` is that of the copy of a shard, by the index's uuid and its number, on a node.
    ///
    /// # Errors
    ///
    /// OpenSearch's, when they have not.
    pub fn check_room(&self, size: impl Fn(&str, u32, &str) -> u64) -> Result<(), OpenSearchError> {
        let low = self.state.metadata.disk.low;
        let disks = self
            .nodes()
            .filter_map(|node| self.state.disk.get(&node.id));
        let room: u64 = disks.map(|disk| low.room(disk)).sum();
        let needed: u64 = self
            .beside()
            .chain([self.meta])
            .map(|meta| {
                let shards = 0..meta.settings.number_of_shards;
                let primaries: u64 = shards
                    .filter_map(|shard| {
                        let node = self.state.allocated(&meta.uuid, shard)?;
                        Some(size(&meta.uuid, shard, &node.id))
                    })
                    .sum();
                // A warm index can do without its replica.
                match self.to {
                    Tier::Warm => primaries,
                    Tier::Hot => primaries.saturating_mul(2),
                }
            })
            .sum();
        if needed < room {
            return Ok(());
        }
        let lacks = match self.to {
            Tier::Warm => "enough space on all warm nodes",
            Tier::Hot => "enough [HOT] capacity. Please add more HOT nodes",
        };
        Err(refused(format!(
            "Rejecting migration request for index [[{}/{}]] since we don't have {lacks}",
            self.meta.name, self.meta.uuid
        )))
    }
}

#[cfg(test)]
mod tests;
