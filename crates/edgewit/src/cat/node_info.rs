//! `_cat/master`, `_cat/cluster_manager`, `_cat/pending_tasks`, `_cat/allocation`, `_cat/thread_pool`,
//! `_cat/repositories` and `_cat/snapshots/{repository}`: the node and snapshot `_cat` APIs monitoring tools probe.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, snapshot::layout, units::bytes_text};

use super::{PARAMS, answer, cluster::host_of};
use crate::{cluster::Cluster, indices::blocking, node::Node, params};

type Params = Query<Vec<(String, String)>>;

const MANAGER: [&str; 4] = ["id", "host", "ip", "node"];
const PENDING: [&str; 4] = ["insertOrder", "timeInQueue", "priority", "source"];
const ALLOCATION: [&str; 9] = [
    "shards",
    "disk.indices",
    "disk.used",
    "disk.avail",
    "disk.total",
    "disk.percent",
    "host",
    "ip",
    "node",
];
const THREAD_POOL: [&str; 5] = ["node_name", "name", "active", "queue", "rejected"];
const REPOSITORIES: [&str; 2] = ["id", "type"];
const SNAPSHOTS: [&str; 11] = [
    "id",
    "status",
    "start_epoch",
    "start_time",
    "end_epoch",
    "end_time",
    "duration",
    "indices",
    "successful_shards",
    "failed_shards",
    "total_shards",
];

/// The thread pools listed: Edgewit runs requests on async workers and blocking threads, not OpenSearch's pools, and
/// only searches wait and are refused as in OpenSearch (ADR 0125), so the counts of the others are zero.
const POOLS: [&str; 8] = [
    "force_merge",
    "generic",
    "get",
    "management",
    "refresh",
    "search",
    "snapshot",
    "write",
];

/// The elected cluster manager: this node on its own, else the one the cluster elected.
fn manager_row(node: &Node, cluster: Option<&Arc<Cluster>>) -> Vec<[String; 4]> {
    if let Some(cluster) = cluster {
        return cluster
            .manager()
            .map(|member| {
                let host = host_of(&member.http);
                [member.id, host.clone(), host, member.name]
            })
            .into_iter()
            .collect();
    }
    let ip = node.publish_address().ip().to_string();
    vec![[node.id.clone(), ip.clone(), ip, node.name.clone()]]
}

fn manager(
    node: &Node,
    cluster: Option<&Arc<Cluster>>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(
        uri,
        query,
        &[
            PARAMS,
            &["local", "cluster_manager_timeout", "master_timeout"],
        ]
        .concat(),
    )?;
    let rows = manager_row(node, cluster);
    answer(query, "cluster_manager", &MANAGER, &rows, |row, column| {
        MANAGER
            .iter()
            .position(|name| *name == column)
            .map(|at| row[at].clone())
    })
}

/// Handles `GET /_cat/cluster_manager`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/cluster_manager", responses((status = 200, description = "The elected cluster manager.")))]
pub async fn cluster_manager(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    manager(&node, cluster.as_ref(), &uri, &query)
}

/// Handles `GET /_cat/master`, the old name of `_cat/cluster_manager`.
///
/// # Errors
///
/// As `_cat/cluster_manager`.
#[utoipa::path(get, path = "/_cat/master", responses((status = 200, description = "The elected cluster manager.")))]
pub async fn master(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    manager(&node, cluster.as_ref(), &uri, &query)
}

/// Handles `GET /_cat/pending_tasks`: the cluster manager's task queue ([`crate::pending_tasks`]).
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/pending_tasks", responses((status = 200, description = "The pending tasks.")))]
pub async fn pending_tasks(
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[PARAMS, crate::pending_tasks::ALLOWED, &["time"]].concat(),
    )?;
    let tasks = crate::pending_tasks::pending(cluster.as_ref());
    answer(&query, "pending_tasks", &PENDING, &tasks, |task, column| {
        Some(match column {
            "insertOrder" => task.insert_order.to_string(),
            "timeInQueue" => {
                duration_text(u64::try_from(task.time_in_queue.as_millis()).unwrap_or(u64::MAX))
            }
            "priority" => task.priority.as_str().to_owned(),
            "source" => task.source.clone(),
            _ => return None,
        })
    })
}

/// Handles `GET /_cat/thread_pool`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/thread_pool", responses((status = 200, description = "The thread pools; only `search` counts what it runs, queues and rejects.")))]
pub async fn thread_pool(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[
            PARAMS,
            &["local", "cluster_manager_timeout", "master_timeout", "size"],
        ]
        .concat(),
    )?;
    let searches = crate::search::pool::node().stats();
    answer(
        &query,
        "thread_pool",
        &THREAD_POOL,
        &POOLS,
        |pool, column| {
            Some(match column {
                "node_name" => node.name.clone(),
                "name" => (*pool).to_owned(),
                count if *pool == "search" => searches[count].to_string(),
                _ => "0".to_owned(),
            })
        },
    )
}

/// Handles `GET /_cat/allocation`: this node's shard copies and disk, and a row for unassigned replicas.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/allocation", responses((status = 200, description = "Shards and disk per node.")))]
pub async fn allocation(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[
            PARAMS,
            &[
                "bytes",
                "local",
                "cluster_manager_timeout",
                "master_timeout",
            ],
        ]
        .concat(),
    )?;
    let (shards, unassigned, indices_bytes) = blocking(move || {
        let open: Vec<_> = engine
            .catalog()
            .list()
            .into_iter()
            .filter(|meta| !meta.closed)
            .collect();
        let shards: u64 = open
            .iter()
            .map(|meta| u64::from(meta.settings.number_of_shards))
            .sum();
        let unassigned: u64 = open
            .iter()
            .map(|meta| {
                u64::from(meta.settings.number_of_shards)
                    * u64::from(meta.settings.number_of_replicas)
            })
            .sum();
        let bytes = engine
            .local_copies()?
            .iter()
            .map(|(_, shard)| shard.size_on_disk())
            .sum::<u64>();
        Ok((shards, unassigned, bytes))
    })
    .await?;
    let disk = fs4::statvfs(&node.data_dir).ok();
    let ip = node.publish_address().ip().to_string();
    let mut rows = vec![Some(shards)];
    if unassigned > 0 {
        rows.push(None);
    }
    answer(
        &query,
        "allocation",
        &ALLOCATION,
        &rows,
        |row, column| match row {
            None => match column {
                "shards" => Some(unassigned.to_string()),
                "node" => Some("UNASSIGNED".to_owned()),
                _ => None,
            },
            Some(shards) => {
                let total = disk.as_ref().map(fs4::FsStats::total_space);
                let avail = disk.as_ref().map(fs4::FsStats::available_space);
                let used = total
                    .zip(avail)
                    .map(|(total, avail)| total.saturating_sub(avail));
                Some(match column {
                    "shards" => shards.to_string(),
                    "disk.indices" => bytes_text(indices_bytes),
                    "disk.used" => bytes_text(used?),
                    "disk.avail" => bytes_text(avail?),
                    "disk.total" => bytes_text(total?),
                    "disk.percent" => (used? * 100).checked_div(total?)?.to_string(),
                    "host" | "ip" => ip.clone(),
                    _ => node.name.clone(),
                })
            }
        },
    )
}

/// Handles `GET /_cat/repositories`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/repositories", responses((status = 200, description = "The snapshot repositories.")))]
pub async fn repositories(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[
            PARAMS,
            &["local", "cluster_manager_timeout", "master_timeout"],
        ]
        .concat(),
    )?;
    let all = blocking(move || Ok(engine.repositories().all()?)).await?;
    let rows: Vec<(String, String)> = all
        .into_iter()
        .map(|(name, repository)| (name, repository.kind))
        .collect();
    answer(
        &query,
        "repositories",
        &REPOSITORIES,
        &rows,
        |(id, kind), column| {
            Some(if column == "id" {
                id.clone()
            } else {
                kind.clone()
            })
        },
    )
}

/// Handles `GET /_cat/snapshots/{repository}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column, a 404 for a missing repository.
#[utoipa::path(
    get,
    path = "/_cat/snapshots/{repository}",
    params(("repository" = String, Path, description = "The repository.")),
    responses((status = 200, description = "The repository's snapshots."))
)]
pub async fn snapshots(
    State(engine): State<Arc<Engine>>,
    Path(repository): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[
            PARAMS,
            &[
                "ignore_unavailable",
                "cluster_manager_timeout",
                "master_timeout",
            ],
        ]
        .concat(),
    )?;
    let infos = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        layout::list(&location, &repository)
    })
    .await?;
    answer(&query, "snapshots", &SNAPSHOTS, &infos, |info, column| {
        let (start, end) = (
            info.start_time_in_millis / 1000,
            info.end_time_in_millis / 1000,
        );
        Some(match column {
            "id" => info.snapshot.clone(),
            "status" => info.state().to_owned(),
            "start_epoch" => start.to_string(),
            "start_time" => super::time_of_day(start),
            "end_epoch" => end.to_string(),
            "end_time" => super::time_of_day(end),
            "duration" => duration_text(
                info.end_time_in_millis
                    .saturating_sub(info.start_time_in_millis),
            ),
            "indices" => info.indices.len().to_string(),
            "successful_shards" => info
                .shards_total
                .saturating_sub(info.shards_failed)
                .to_string(),
            "failed_shards" => info.shards_failed.to_string(),
            "total_shards" => info.shards_total.to_string(),
            _ => return None,
        })
    })
}

/// A duration as OpenSearch's `TimeValue` writes it: the largest unit it reaches, with one decimal when needed
/// (`150ms`, `1.5s`, `2m`).
#[must_use]
pub(crate) fn duration_text(millis: u64) -> String {
    const UNITS: [(u64, &str); 4] = [
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "m"),
        (1000, "s"),
    ];
    for (size, unit) in UNITS {
        if millis >= size {
            let tenths = millis * 10 / size;
            return if tenths.is_multiple_of(10) {
                format!("{}{unit}", tenths / 10)
            } else {
                format!("{}.{}{unit}", tenths / 10, tenths % 10)
            };
        }
    }
    if millis == 0 {
        "0s".to_owned()
    } else {
        format!("{millis}ms")
    }
}

#[cfg(test)]
mod tests;
