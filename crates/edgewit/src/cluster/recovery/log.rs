//! The peer recoveries a node took as a replica (ADR 0053): for each shard copy here, the last whole copy or
//! catch-up its primary sent, so `GET /_recovery` can show where a copy came from and how much it took.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use edgewit_cluster::ClusterState;
use edgewit_core::pace::Pace;
use serde::{Deserialize, Serialize};

use super::{
    super::{Cluster, route::Context},
    limits::Taking,
    queue::Sending,
};

/// The transport path a node answers with the recoveries it took.
pub const PATH: &str = "/_cluster_internal/recoveries";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// One peer recovery of a shard copy on `target`, from the primary on `source`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecovery {
    pub uuid: String,
    pub shard: u32,
    /// Node ids.
    pub source: String,
    pub target: String,
    /// Only the operations the copy missed (ADR 0052), not a whole copy.
    pub catch_up: bool,
    /// Milliseconds since the Unix epoch: the first and the last part.
    pub start_ms: u64,
    pub stop_ms: u64,
    /// Operations (documents and deletes) and their bytes received.
    pub ops: u64,
    pub bytes: u64,
    /// The copy is in sync: the recovery is over.
    pub done: bool,
}

impl PeerRecovery {
    /// Whether `state` has the copy in sync, or made it the primary.
    fn is_over(&self, state: &ClusterState) -> bool {
        let copies = state.copies(&self.uuid, self.shard);
        copies.is_some_and(|copies| {
            copies.in_sync.contains(&self.target) || copies.primary.as_ref() == Some(&self.target)
        })
    }
}

/// The recoveries this node took, by index uuid and shard number.
#[derive(Debug, Default)]
pub struct Recoveries {
    took: Mutex<HashMap<(String, u32), PeerRecovery>>,
    /// Those under way that take a place (ADR 0468).
    pub taking: Taking,
    pub pace: Pace,
    /// What it sent to the replicas that copy its segments, when these have a rate of their own.
    pub pace_of_segments: Pace,
    /// The copies on other nodes that are sent parts while writes go on.
    pub sending: Sending,
}

impl Recoveries {
    fn lock(&self) -> MutexGuard<'_, HashMap<(String, u32), PeerRecovery>> {
        self.took
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A recovery of shard `shard` of `uuid` on `target` from `source` starts, replacing the one before.
    pub fn start(&self, uuid: &str, shard: u32, source: &str, target: &str, catch_up: bool) {
        let now = now_ms();
        self.lock().insert(
            (uuid.to_owned(), shard),
            PeerRecovery {
                uuid: uuid.to_owned(),
                shard,
                source: source.to_owned(),
                target: target.to_owned(),
                catch_up,
                start_ms: now,
                stop_ms: now,
                ops: 0,
                bytes: 0,
                done: false,
            },
        );
    }

    /// A part of `ops` operations of `bytes` bytes arrived for shard `shard` of `uuid`.
    pub fn add(&self, uuid: &str, shard: u32, ops: u64, bytes: u64) {
        if let Some(recovery) = self.lock().get_mut(&(uuid.to_owned(), shard)) {
            recovery.ops += ops;
            recovery.bytes += bytes;
            recovery.stop_ms = now_ms();
        }
    }

    /// The recoveries of this node, each marked done once `cluster`'s state has the copy in sync, or made it the
    /// primary.
    #[must_use]
    pub fn list(&self, cluster: &Cluster) -> Vec<PeerRecovery> {
        let state = cluster.state();
        self.lock()
            .values()
            .map(|recovery| PeerRecovery {
                done: recovery.is_over(&state),
                ..recovery.clone()
            })
            .collect()
    }
}

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The transport endpoint: the recoveries this node took.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Response {
    Json(context.cluster.recoveries.list(&context.cluster)).into_response()
}

/// The recoveries every live data node took. A node that does not answer leaves its recoveries out.
pub async fn gather(cluster: &Cluster) -> Vec<PeerRecovery> {
    let state = cluster.state();
    let remote = state
        .live_members()
        .filter(|member| member.is_data() && member.id != cluster.local.id)
        .map(|member| {
            cluster
                .client
                .post_json::<_, Vec<PeerRecovery>>(&member.transport, PATH, &(), TIMEOUT)
        });
    let mut all = cluster.recoveries.list(cluster);
    for answer in futures_util::future::join_all(remote).await {
        all.extend(answer.unwrap_or_default());
    }
    settle(&cluster.state(), &mut all);
    all
}

/// Marks the recoveries `state` has over: a node may not have applied yet that its copy is in sync.
fn settle(state: &ClusterState, recoveries: &mut [PeerRecovery]) {
    for recovery in recoveries {
        recovery.done |= recovery.is_over(state);
    }
}

#[cfg(test)]
mod tests;
