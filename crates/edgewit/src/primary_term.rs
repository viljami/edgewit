//! The primary term of a shard in a cluster (ADR 0105): what the cluster state this node last applied says.

use std::sync::Arc;

use edgewit_core::{engine::Engine, shard::PrimaryTerms};

use crate::cluster::Cluster;

struct ClusterTerms(Arc<Cluster>);

impl std::fmt::Debug for ClusterTerms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClusterTerms")
    }
}

impl PrimaryTerms for ClusterTerms {
    fn primary_term(&self, uuid: &str, number: u32) -> u64 {
        let state = self.0.state();
        let copies = state
            .allocation
            .get(uuid)
            .and_then(|shards| shards.get(usize::try_from(number).ok()?));
        // An index this node learned of before its allocation has its first primary to come.
        copies.map_or(1, |copies| copies.term.max(1))
    }
}

/// Makes the shards of `engine` show the primary terms of `cluster`; a single node's stay 1.
pub(crate) fn follow(engine: &Engine, cluster: Option<&Arc<Cluster>>) {
    if let Some(cluster) = cluster {
        engine.set_primary_terms(Arc::new(ClusterTerms(Arc::clone(cluster))));
    }
}
