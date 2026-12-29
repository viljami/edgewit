//! Nodes whose disk fails (ADR 0478). Such a node still answers, so it says itself that it is unwell: to the cluster
//! manager, twice a second, which leaves it out of the live nodes until it has been quiet for [`LIVENESS`]. The other
//! copies of its shards then take over, as when a node ends. A manager that is unwell hands the cluster to another voter,
//! and no unwell node stands for election.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError, atomic::Ordering},
    time::{Duration, Instant},
};

use axum::{Json, extract::State};
use edgewit_cluster::ClusterState;
use serde::{Deserialize, Serialize};

use super::{Cluster, discovery::LIVENESS, quorum, route::Context};

/// The transport path on which the manager hears of a node that is unwell.
pub const PATH: &str = "/_cluster_internal/unwell";

/// How long the manager may take to answer.
const TIMEOUT: Duration = Duration::from_secs(2);

/// A node that is unwell, and why.
#[derive(Debug, Serialize, Deserialize)]
pub struct Unwell {
    node: String,
    why: String,
}

/// When each node last said that it is unwell.
#[derive(Debug, Default)]
pub struct Reports(Mutex<BTreeMap<String, Instant>>);

impl Reports {
    /// Keeps the word of `node`; whether it is news.
    fn note(&self, node: &str) -> bool {
        let is_news = !self.names(node);
        let mut reports = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        reports.insert(node.to_owned(), Instant::now());
        is_news
    }

    /// Whether `node` said within [`LIVENESS`] that it is unwell.
    #[must_use]
    pub fn names(&self, node: &str) -> bool {
        let reports = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        reports.get(node).is_some_and(|at| at.elapsed() < LIVENESS)
    }
}

/// The manager's endpoint: leaves the node out of the live ones.
pub async fn endpoint(State(context): State<Arc<Context>>, Json(unwell): Json<Unwell>) -> Json<()> {
    if context.cluster.unwell.note(&unwell.node) {
        tracing::warn!("node [{}] is left out: {}", unwell.node, unwell.why);
    }
    Json(())
}

/// Tells the cluster `why` this node is unwell, if it is.
pub async fn tell(cluster: &Cluster, why: Option<&str>) {
    let voting = quorum::voting(cluster);
    // A manager that could not hand over has to be able to go on.
    let steps_back = why.is_some() && !cluster.is_leader() && voting.len() > 1;
    if cluster.steps_back.swap(steps_back, Ordering::Relaxed) != steps_back {
        cluster.raft.runtime_config().elect(!steps_back);
    }
    let Some(why) = why else { return };
    if cluster.is_leader() {
        if let Some(next) = next_manager(
            &cluster.state(),
            &cluster.local.id,
            &voting,
            &cluster.unwell,
        ) {
            tracing::warn!("handing the cluster over: {why}");
            if let Err(err) = cluster.raft.trigger().transfer_leader(next).await {
                tracing::debug!("handing the cluster over: {err}");
            }
        }
    } else if let Some((_, manager)) = cluster.leader() {
        let unwell = Unwell {
            node: cluster.local.id.clone(),
            why: why.to_owned(),
        };
        let told = cluster
            .client
            .post_json::<_, ()>(&manager, PATH, &unwell, TIMEOUT);
        if let Err(err) = told.await {
            tracing::debug!("telling the cluster manager that this node is unwell: {err}");
        }
    }
}

/// The live voter, by Raft id, that `local` hands the cluster to: none that is unwell too.
fn next_manager(
    state: &ClusterState,
    local: &str,
    voting: &BTreeSet<u64>,
    unwell: &Reports,
) -> Option<u64> {
    let mut others = state.live_members().filter(|member| {
        member.id != local && voting.contains(&member.raft_id) && !unwell.names(&member.id)
    });
    others.next().map(|member| member.raft_id)
}

#[cfg(test)]
mod tests;
