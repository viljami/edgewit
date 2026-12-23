//! How far this node's replicas are behind their primaries with segment replication (ADR 0100), for
//! `_cat/segment_replication`: a replica counts the commits its primary told it of and it does not hold yet.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use axum::{Json, extract::State};
use edgewit_cluster::ClusterState;
use serde::{Deserialize, Serialize};

use super::super::{Cluster, route::Context};

/// The transport path a node answers with the lag of its replicas.
pub const PATH: &str = "/_cluster_internal/segments/lag";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The lag of a replica.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lag {
    pub uuid: String,
    pub shard: u32,
    /// The primary's commits the replica was told of and does not hold.
    pub checkpoints: u64,
    /// The bytes still to copy, once the replica knows them.
    pub bytes: u64,
    /// Milliseconds since the first of those commits.
    pub current_ms: u64,
    /// Milliseconds the last copy took, from the first commit it caught up with.
    pub last_ms: u64,
}

/// A replica's commits to copy, by when it was told of each, and how its last copy went.
#[derive(Debug, Default)]
struct Waiting {
    told: Vec<Instant>,
    bytes: u64,
    last: Duration,
}

/// The lags of this node's replicas, by index uuid and shard number.
#[derive(Debug, Default)]
pub struct Lags(Mutex<HashMap<(String, u32), Waiting>>);

impl Lags {
    fn lock(&self) -> MutexGuard<'_, HashMap<(String, u32), Waiting>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The primary has a new commit of shard `shard` of `uuid`.
    pub fn told(&self, uuid: &str, shard: u32) {
        let mut all = self.lock();
        let waiting = all.entry((uuid.to_owned(), shard)).or_default();
        waiting.told.push(Instant::now());
    }

    /// `bytes` of the primary's commit are still to copy.
    pub fn left(&self, uuid: &str, shard: u32, bytes: u64) {
        if let Some(waiting) = self.lock().get_mut(&(uuid.to_owned(), shard)) {
            waiting.bytes = bytes;
        }
    }

    /// The replica holds every commit it was told of before `asked`, when it asked for the primary's last one.
    pub fn caught_up(&self, uuid: &str, shard: u32, asked: Instant) {
        if let Some(waiting) = self.lock().get_mut(&(uuid.to_owned(), shard)) {
            if let Some(first) = waiting.told.first().filter(|told| **told <= asked) {
                waiting.last = first.elapsed();
            }
            waiting.told.retain(|told| *told > asked);
            waiting.bytes = 0;
        }
    }

    /// The lag of each replica `state` still has on node `node`; the others are forgotten.
    fn list(&self, state: &ClusterState, node: &str) -> Vec<Lag> {
        let mut all = self.lock();
        all.retain(|(uuid, shard), _| {
            let copies = state.copies(uuid, *shard);
            copies.is_some_and(|copies| copies.replicas.iter().any(|replica| replica == node))
        });
        let ms = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
        all.iter()
            .map(|((uuid, shard), waiting)| Lag {
                uuid: uuid.clone(),
                shard: *shard,
                checkpoints: waiting.told.len() as u64,
                bytes: waiting.bytes,
                current_ms: waiting.told.first().map_or(0, |told| ms(told.elapsed())),
                last_ms: ms(waiting.last),
            })
            .collect()
    }
}

/// The transport endpoint: the lag of this node's replicas.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Json<Vec<Lag>> {
    let cluster = &context.cluster;
    Json(cluster.lags.list(&cluster.state(), &cluster.local.id))
}

/// The lags of the replicas of every live data node, by index uuid, shard number and node id. A node that does not
/// answer leaves its replicas out.
pub async fn gather(cluster: &Cluster) -> BTreeMap<(String, u32, String), Lag> {
    let state = cluster.state();
    let nodes = state.live_members().filter(|member| member.is_data());
    let asked = nodes.map(|member| async {
        let lags = if member.id == cluster.local.id {
            cluster.lags.list(&state, &member.id)
        } else {
            let lags =
                cluster
                    .client
                    .post_json::<_, Vec<Lag>>(&member.transport, PATH, &(), TIMEOUT);
            cluster
                .unless_gone(&member.id, lags)
                .await
                .unwrap_or_default()
        };
        lags.into_iter()
            .map(|lag| ((lag.uuid.clone(), lag.shard, member.id.clone()), lag))
            .collect::<Vec<_>>()
    });
    let answers = futures_util::future::join_all(asked).await;
    answers.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests;
