//! The manager's disk monitor (ADR 0054), as OpenSearch's cluster info service: every `cluster.info.update.interval`
//! (default `30s`) the elected manager asks each live data node how full the disk under its `data_dir` is, and
//! records the answers in the cluster state when they changed enough to matter, so allocation keeps copies off full
//! disks.

use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{
    ClusterState, Command,
    state::disk::{DiskUsage, Level},
};

use super::{Cluster, route::Context};
use crate::node::Node;

/// The transport path a node answers with its disk usage.
pub const PATH: &str = "/_cluster_internal/disk";

/// The setting that says how often the manager measures, and its OpenSearch default.
pub const INTERVAL: &str = "cluster.info.update.interval";
const DEFAULT_INTERVAL: Duration = Duration::from_secs(30);

/// How often the monitor looks whether it is time to measure.
const LOOK: Duration = Duration::from_secs(1);

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The version that applies [`Command::Disk`]: an older node could not read it.
const SINCE: (u64, u64) = (3, 15);

/// The disk under `data_dir`: its size and the bytes free to this process.
#[must_use]
pub fn usage(data_dir: &Path) -> Option<DiskUsage> {
    let stats = fs4::statvfs(data_dir).ok()?;
    Some(DiskUsage {
        total: stats.total_space(),
        free: stats.available_space(),
    })
}

/// The transport endpoint: this node's disk usage, none when it cannot be read.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Response {
    Json(usage(&context.node.data_dir)).into_response()
}

/// Measures the disks while this node is the manager, until the process ends. It looks at the interval every
/// second, so a new `cluster.info.update.interval` takes effect at once.
pub async fn run(cluster: Arc<Cluster>, node: Arc<Node>) {
    let mut last = tokio::time::Instant::now();
    loop {
        tokio::time::sleep(LOOK).await;
        let interval = node
            .settings
            .get(INTERVAL)
            .and_then(|text| crate::params::duration(&text))
            .unwrap_or(DEFAULT_INTERVAL);
        if last.elapsed() < interval {
            continue;
        }
        last = tokio::time::Instant::now();
        if cluster.is_leader()
            && runs_since(&cluster.state(), SINCE)
            && let Err(err) = measure(&cluster, &node).await
        {
            tracing::debug!("disk monitor: {err}");
        }
    }
}

/// Asks every live data node for its disk usage, and records it when it [`changed`].
async fn measure(cluster: &Cluster, node: &Node) -> Result<(), String> {
    let state = cluster.state();
    let asks = state
        .live_members()
        .filter(|member| member.is_data())
        .map(|member| async move {
            let usage = if member.id == cluster.local.id {
                usage(&node.data_dir)
            } else {
                cluster
                    .client
                    .post_json::<_, Option<DiskUsage>>(&member.transport, PATH, &(), TIMEOUT)
                    .await
                    .ok()
                    .flatten()
            };
            usage.map(|usage| (member.id.clone(), usage))
        });
    let disks: BTreeMap<String, DiskUsage> = futures_util::future::join_all(asks)
        .await
        .into_iter()
        .flatten()
        .collect();
    if changed(&state, &disks) {
        cluster.propose(Command::Disk(disks)).await?;
    }
    Ok(())
}

/// Whether `disks` differ from what `state` holds enough to record: another set of nodes, a node at another
/// watermark level, or a node whose free space moved by more than a hundredth of its disk.
#[must_use]
pub fn changed(state: &ClusterState, disks: &BTreeMap<String, DiskUsage>) -> bool {
    let known = &state.disk;
    let thresholds = &state.metadata.disk;
    let level = |disk: &DiskUsage| -> Level { thresholds.level(disk) };
    !known.keys().eq(disks.keys())
        || known.values().zip(disks.values()).any(|(old, new)| {
            level(old) != level(new)
                || old.total != new.total
                || old.free.abs_diff(new.free) > new.total / 100
        })
}

/// Whether every member runs `version` or later.
#[must_use]
pub fn runs_since(state: &ClusterState, version: (u64, u64)) -> bool {
    state.members.values().all(|member| {
        let mut parts = member
            .version
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0));
        (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= version
    })
}

#[cfg(test)]
mod tests;
