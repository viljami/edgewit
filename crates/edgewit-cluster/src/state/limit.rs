//! How many shard copies one node may hold (ADR 0141), as OpenSearch's `shards_limit` decider:
//! `cluster.routing.allocation.total_shards_per_node` for all of them, and
//! `index.routing.allocation.total_shards_per_node` for those of one index.

use serde::{Deserialize, Serialize};

use super::{ClusterState, load::Load};

/// The cluster setting.
pub const CLUSTER: &str = "cluster.routing.allocation.total_shards_per_node";
/// The index setting.
pub const INDEX: &str = "index.routing.allocation.total_shards_per_node";

/// A limit, as set: none when it is not above 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PerNode(pub i32);

/// OpenSearch's default, `-1`.
impl Default for PerNode {
    fn default() -> Self {
        Self(-1)
    }
}

impl PerNode {
    /// Whether it is the default.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether `count` copies are too many.
    fn exceeded_by(self, count: usize) -> bool {
        self.0 > 0 && usize::try_from(self.0).is_ok_and(|limit| count > limit)
    }
}

impl ClusterState {
    /// The cluster's limit and that of index `uuid`: none until every member applies them.
    fn limits(&self, load: &Load, uuid: &str) -> (PerNode, PerNode) {
        if !load.by_index() {
            return <_>::default();
        }
        let index = self.metadata.indices.get(uuid);
        (
            self.metadata.per_node,
            index.map_or_else(PerNode::default, |index| index.per_node),
        )
    }

    /// Why `node` may not hold the copies of index `uuid` that `load` counts on it, with one more when `adding`, as
    /// OpenSearch says it.
    #[must_use]
    pub fn over_limit(&self, load: &Load, uuid: &str, node: &str, adding: bool) -> Option<String> {
        let (cluster, index) = self.limits(load, uuid);
        let (all, of_index) = (load.total(node), load.of(uuid, node));
        let more = usize::from(adding);
        if cluster.exceeded_by(all + more) {
            return Some(format!(
                "too many shards [{all}] allocated to this node, cluster setting [{CLUSTER}={}]",
                cluster.0
            ));
        }
        index.exceeded_by(of_index + more).then(|| {
            let name = self.metadata.indices.get(uuid).map_or("", |i| &i.name);
            format!(
                "too many shards [{of_index}] allocated to this node for index [{name}], index setting [{INDEX}={}]",
                index.0
            )
        })
    }

    /// Why `node` may, as OpenSearch says it. Edgewit has no limits on primaries, which count as unset.
    #[must_use]
    pub(super) fn within_limit(&self, load: &Load, uuid: &str, node: &str) -> String {
        let (PerNode(cluster), PerNode(index)) = self.limits(load, uuid);
        if cluster <= 0 && index <= 0 {
            return format!(
                "total shard limits are disabled: [index: {index}, index primary: -1, cluster: {cluster}, cluster \
                 primary: -1] <= 0"
            );
        }
        format!(
            "the shard count [{}] for this node is under the index limit [{index}], index primary limit [-1], cluster \
             level node limit [{cluster}] and cluster level primary node limit [-1]",
            load.total(node)
        )
    }
}

#[cfg(test)]
mod tests;
