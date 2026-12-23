//! `GET /_remotestore/stats/{index}[/{shard}]` (ADR 0142): what the primaries of remote-backed indices uploaded, how
//! far the uploads are behind, and what a restored one downloaded. Each node answers for the primaries it holds.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/remote-store/remote-store-stats-api/>

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    shard::remote::stats::{BackupStats, Lag, Stats},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    cluster::{Cluster, route::Context},
    indices::blocking,
    node::Node,
    params, render,
};

/// The transport path a node answers with the statistics of its primaries.
pub const PATH: &str = "/_cluster_internal/remote_store/stats";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

const PARAMS: &[&str] = &["local"];

type Params = Query<Vec<(String, String)>>;
type States = (
    State<Arc<Engine>>,
    State<Arc<Node>>,
    State<Option<Arc<Cluster>>>,
);

/// A shard, by index uuid and number.
type Key = (String, u32);

/// The statistics of a primary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Primary {
    shard: Key,
    node: String,
    stats: BackupStats,
}

/// Handles `GET /_remotestore/stats/{index}`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index.
#[utoipa::path(
    get,
    path = "/_remotestore/stats/{index}",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "What each remote-backed primary uploaded and downloaded.", content_type = "application/json"))
)]
pub async fn index(
    states: States,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    respond(states, index, None, (&uri, &query)).await
}

/// Handles `GET /_remotestore/stats/{index}/{shard}`.
///
/// # Errors
///
/// As [`index`].
#[utoipa::path(
    get,
    path = "/_remotestore/stats/{index}/{shard}",
    params(
        ("index" = String, Path, description = "An index expression."),
        ("shard" = String, Path, description = "A shard number.")
    ),
    responses((status = 200, description = "What the primary uploaded and downloaded.", content_type = "application/json"))
)]
pub async fn shard(
    states: States,
    Path((index, shard)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    respond(states, index, Some(shard), (&uri, &query)).await
}

async fn respond(
    (State(engine), State(node), State(cluster)): States,
    expr: String,
    shard: Option<String>,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let local = params::boolean(query, "local")?.unwrap_or(false);
    let catalog = Arc::clone(&engine);
    let indices = blocking(move || {
        let catalog = catalog.catalog();
        let names = catalog.resolve(&expr)?;
        Ok(names
            .iter()
            .filter_map(|name| catalog.get(name))
            .filter(|meta| !meta.closed && meta.settings.remote_store.is_some())
            .collect::<Vec<_>>())
    })
    .await?;
    let shards: Vec<Key> = indices
        .iter()
        .flat_map(|meta| (0..meta.settings.number_of_shards).map(|n| (meta.uuid.clone(), n)))
        .filter(|(_, number)| {
            shard
                .as_ref()
                .is_none_or(|shard| *shard == number.to_string())
        })
        .collect();
    let primaries = match &cluster {
        Some(cluster) if !local => gather(cluster, &engine, &shards).await,
        _ => here(engine, shards.clone(), node.id.clone()).await,
    };
    Ok(render::json(
        &answer(&indices, shards.len(), &primaries),
        pretty,
    ))
}

/// The transport endpoint: the statistics of the primaries among the shards asked for that this node holds.
pub async fn endpoint(
    State(context): State<Arc<Context>>,
    Json(shards): Json<Vec<Key>>,
) -> Json<Vec<Primary>> {
    let node = context.cluster.local.id.clone();
    Json(here(Arc::clone(&context.engine), shards, node).await)
}

/// The statistics of those of `shards` whose primary is on this node, `node`.
async fn here(engine: Arc<Engine>, shards: Vec<Key>, node: String) -> Vec<Primary> {
    let read = move || {
        let indices: BTreeMap<String, IndexMeta> = engine
            .catalog()
            .list()
            .into_iter()
            .map(|meta| (meta.uuid.clone(), meta))
            .collect();
        let primaries = shards.into_iter().filter_map(|shard| {
            let meta = indices.get(&shard.0)?;
            let stats = engine.backup_stats(meta, shard.1).ok()??;
            Some(Primary {
                shard,
                node: node.clone(),
                stats,
            })
        });
        primaries.collect()
    };
    tokio::task::spawn_blocking(read).await.unwrap_or_default()
}

/// The statistics of `shards` from every node that holds one of their primaries. A node that does not answer leaves
/// its own out.
async fn gather(cluster: &Cluster, engine: &Arc<Engine>, shards: &[Key]) -> Vec<Primary> {
    let state = cluster.state();
    let mut by_node: BTreeMap<String, Vec<Key>> = BTreeMap::new();
    for shard in shards {
        if let Some(member) = state.allocated(&shard.0, shard.1) {
            by_node
                .entry(member.id.clone())
                .or_default()
                .push(shard.clone());
        }
    }
    let asked = by_node.into_iter().map(|(node, shards)| {
        let state = &state;
        async move {
            if node == cluster.local.id {
                return here(Arc::clone(engine), shards, node).await;
            }
            let Some(member) = state.members.get(&node) else {
                return Vec::new();
            };
            let answer = cluster
                .client
                .post_json(&member.transport, PATH, &shards, TIMEOUT);
            cluster.unless_gone(&node, answer).await.unwrap_or_default()
        }
    });
    let answers = futures_util::future::join_all(asked).await;
    answers.into_iter().flatten().collect()
}

/// OpenSearch's answer for `primaries`, of the `asked` shards of `indices`.
fn answer(indices: &[IndexMeta], asked: usize, primaries: &[Primary]) -> Value {
    let mut shown = Map::new();
    for meta in indices {
        let shards: Map<String, Value> = primaries
            .iter()
            .filter(|primary| primary.shard.0 == meta.uuid)
            .map(|primary| (primary.shard.1.to_string(), json!([show(primary)])))
            .collect();
        if !shards.is_empty() {
            shown.insert(meta.name.clone(), json!({ "shards": shards }));
        }
    }
    json!({
        "_shards": {
            "total": asked,
            "successful": primaries.len(),
            "failed": asked.saturating_sub(primaries.len()),
        },
        "indices": shown,
    })
}

fn show(primary: &Primary) -> Value {
    let stats = &primary.stats;
    let (commit, records) = stats.brought.as_ref().map_or_else(
        || (json!({}), json!({})),
        |(commit, records)| (commit_download(commit), records_download(records)),
    );
    json!({
        "routing": {"state": "STARTED", "primary": true, "node": primary.node},
        "segment": {
            "download": commit,
            "upload": commit_upload(&stats.commits, &stats.lag),
        },
        "translog": {"upload": records_upload(&stats.records), "download": records},
    })
}

/// `time` in milliseconds since the Unix epoch, 0 for none.
fn millis(time: Option<SystemTime>) -> u64 {
    let since = time.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
    since.map_or(0, whole)
}

fn whole(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

fn count(stats: &Stats) -> Value {
    json!({"started": stats.started, "succeeded": stats.succeeded, "failed": stats.failed})
}

fn bytes(stats: &Stats) -> Value {
    json!({
        "started_bytes": stats.started_bytes,
        "succeeded_bytes": stats.succeeded_bytes,
        "failed_bytes": stats.failed_bytes,
    })
}

fn commit_upload(stats: &Stats, lag: &Lag) -> Value {
    if stats.started == 0 {
        return json!({});
    }
    let averages = stats.averages();
    let (local, remote) = (millis(lag.committed), millis(lag.uploaded));
    let behind = match lag.commits {
        0 => 0,
        _ => local.saturating_sub(remote),
    };
    json!({
        "local_refresh_timestamp_in_millis": local,
        "remote_refresh_timestamp_in_millis": remote,
        "refresh_time_lag_in_millis": behind,
        "refresh_lag": lag.commits,
        "bytes_lag": lag.bytes,
        "backpressure_rejection_count": 0,
        "consecutive_failure_count": stats.failed_in_a_row,
        "total_uploads": count(stats),
        "total_upload_size": bytes(stats),
        "remote_refresh_size_in_bytes": {
            "last_successful": stats.last_bytes,
            "moving_avg": averages.bytes,
        },
        "upload_speed_in_bytes_per_sec": {"moving_avg": averages.bytes_per_sec},
        "remote_refresh_latency_in_millis": {"moving_avg": averages.ms},
    })
}

fn commit_download(stats: &Stats) -> Value {
    let averages = stats.averages();
    json!({
        "last_sync_timestamp": millis(stats.last_success),
        "total_download_size": bytes(stats),
        "download_size_in_bytes": {
            "last_successful": stats.last_bytes,
            "moving_avg": averages.bytes,
        },
        "download_speed_in_bytes_per_sec": {"moving_avg": averages.bytes_per_sec},
    })
}

fn records_upload(stats: &Stats) -> Value {
    if stats.started == 0 {
        return json!({});
    }
    let averages = stats.averages();
    json!({
        "last_successful_upload_timestamp": millis(stats.last_success),
        "total_uploads": count(stats),
        "total_upload_size": bytes(stats),
        "total_upload_time_in_millis": whole(stats.took),
        "upload_size_in_bytes": {"moving_avg": averages.bytes},
        "upload_speed_in_bytes_per_sec": {"moving_avg": averages.bytes_per_sec},
        "upload_time_in_millis": {"moving_avg": averages.ms},
    })
}

fn records_download(stats: &Stats) -> Value {
    let averages = stats.averages();
    json!({
        "last_successful_download_timestamp": millis(stats.last_success),
        "total_downloads": {"succeeded": stats.succeeded},
        "total_download_size": {"succeeded_bytes": stats.succeeded_bytes},
        "total_download_time_in_millis": whole(stats.took),
        "download_size_in_bytes": {"moving_avg": averages.bytes},
        "download_speed_in_bytes_per_sec": {"moving_avg": averages.bytes_per_sec},
        "download_time_in_millis": {"moving_avg": averages.ms},
    })
}

#[cfg(test)]
mod tests;
