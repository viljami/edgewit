//! `cluster.max_shards_per_node` (ADR 0133): the catalog's shard limit is the setting times the data nodes.

use std::sync::Arc;

use edgewit_core::engine::Engine;

use crate::{cluster::Cluster, node::Node};

/// Makes the catalog of `engine` keep to the setting `node` holds: for one node, or for each live data node of
/// `cluster`. As in OpenSearch, a cluster without a data node has no limit yet.
pub(crate) fn follow(engine: &Engine, node: &Arc<Node>, cluster: Option<&Arc<Cluster>>) {
    let settings = Arc::clone(&node.settings);
    let cluster = cluster.cloned();
    engine.catalog().limit_shards(move || {
        let data = cluster.as_ref().map_or(1, |cluster| {
            cluster
                .state()
                .live_members()
                .filter(|member| member.is_data())
                .count()
        });
        match u64::try_from(data).unwrap_or(u64::MAX) {
            0 => u64::MAX,
            data => settings.max_shards_per_node().saturating_mul(data),
        }
    });
}
