//! `_cat/master`, `_cat/cluster_manager`, `_cat/pending_tasks`, `_cat/thread_pool`,
//! `_cat/repositories` and `_cat/snapshots/{repository}`: the node and snapshot `_cat` APIs monitoring tools probe.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{catalog::glob_matches, engine::Engine, error::IndexError};

use super::{
    cluster::host_of,
    columns::{CLUSTER_MANAGER, PENDING_TASKS, REPOSITORIES, SNAPSHOTS, THREAD_POOL},
    table::Cell,
};
use crate::{cluster::Cluster, error::OpenSearchError, indices::blocking, node::Node};

type Params = Query<Vec<(String, String)>>;

/// The parameters of `_cat/snapshots`.
const SNAPSHOTS_ACCEPT: [&str; 3] = [
    "ignore_unavailable",
    "cluster_manager_timeout",
    "master_timeout",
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
    if let Some(help) = CLUSTER_MANAGER.check(
        uri,
        query,
        &["local", "cluster_manager_timeout", "master_timeout"],
    )? {
        return Ok(help);
    }
    let rows = manager_row(node, cluster);
    CLUSTER_MANAGER.answer(query, &rows, |[id, host, ip, name], column| {
        let text = match column {
            "id" => id,
            "host" => host,
            "ip" => ip,
            _ => name,
        };
        Some(text.as_str().into())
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
    let accepted = [crate::pending_tasks::ALLOWED, &["time"]].concat();
    if let Some(help) = PENDING_TASKS.check(&uri, &query, &accepted)? {
        return Ok(help);
    }
    let tasks = crate::pending_tasks::pending(cluster.as_ref());
    PENDING_TASKS.answer(&query, &tasks, |task, column| {
        Some(match column {
            "insertOrder" => Cell::Number(task.insert_order),
            "timeInQueue" => {
                let ms = task.time_in_queue.as_millis();
                Cell::Millis(u64::try_from(ms).unwrap_or(u64::MAX))
            }
            "priority" => task.priority.as_str().into(),
            _ => task.source.as_str().into(),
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
    pools(&node, "*", (&uri, &query))
}

/// Handles `GET /_cat/thread_pool/{thread_pools}`.
///
/// # Errors
///
/// As [`thread_pool`].
#[utoipa::path(
    get,
    path = "/_cat/thread_pool/{thread_pools}",
    params(("thread_pools" = String, Path, description = "A comma list of names and `*` patterns.")),
    responses((status = 200, description = "The thread pools of those names."))
)]
pub async fn thread_pool_of(
    State(node): State<Arc<Node>>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    pools(&node, &names, (&uri, &query))
}

fn pools(
    node: &Node,
    names: &str,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    let accepted = ["local", "cluster_manager_timeout", "master_timeout", "size"];
    if let Some(help) = THREAD_POOL.check(uri, query, &accepted)? {
        return Ok(help);
    }
    let searches = crate::search::pool::node().stats();
    // `_all` is a name like any other here, and no pool has it.
    let patterns: Vec<&str> = names.split(',').filter(|name| *name != "_all").collect();
    let asked = |pool: &&str| patterns.iter().any(|name| glob_matches(name, pool));
    let shown: Vec<&str> = POOLS.into_iter().filter(asked).collect();
    THREAD_POOL.answer(query, &shown, |pool, column| {
        Some(match column {
            "node_name" => node.name.as_str().into(),
            "name" => (*pool).into(),
            count if *pool == "search" => Cell::Number(searches[count].as_u64()?),
            _ => Cell::Number(0),
        })
    })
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
    if let Some(help) = REPOSITORIES.check(
        &uri,
        &query,
        &["local", "cluster_manager_timeout", "master_timeout"],
    )? {
        return Ok(help);
    }
    let all = blocking(move || Ok(engine.repositories().all()?)).await?;
    let rows: Vec<(String, String)> = all
        .into_iter()
        .map(|(name, repository)| (name, repository.kind))
        .collect();
    REPOSITORIES.answer(&query, &rows, |(id, kind), column| {
        let text = if column == "id" { id } else { kind };
        Some(text.as_str().into())
    })
}

/// Handles `GET /_cat/snapshots`, which only has `help`: the snapshots are those of a repository.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, and without `help`.
#[utoipa::path(
    get,
    path = "/_cat/snapshots",
    responses(
        (status = 200, description = "The columns, with `help`."),
        (status = 400, description = "The repository is missing."),
    )
)]
pub async fn snapshots_of_none(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    let refused = || OpenSearchError::from(IndexError::validation("repository is missing"));
    let help = SNAPSHOTS.check(&uri, &query, &SNAPSHOTS_ACCEPT)?;
    Ok(help.ok_or_else(refused)?)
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
    if let Some(help) = SNAPSHOTS.check(&uri, &query, &SNAPSHOTS_ACCEPT)? {
        return Ok(help);
    }
    let infos = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        engine.repositories().snapshots(&location, &repository)
    })
    .await?;
    SNAPSHOTS.answer(&query, &infos, |info, column| {
        let (start, end) = (
            info.start_time_in_millis / 1000,
            info.end_time_in_millis / 1000,
        );
        Some(match column {
            "id" => info.snapshot.as_str().into(),
            "status" => info.state().into(),
            "start_epoch" => Cell::Number(start),
            "start_time" => super::time_of_day(start).into(),
            "end_epoch" => Cell::Number(end),
            "end_time" => super::time_of_day(end).into(),
            "duration" => Cell::Millis(
                info.end_time_in_millis
                    .saturating_sub(info.start_time_in_millis),
            ),
            "indices" => Cell::Number(super::number(info.indices.len())),
            "successful_shards" => {
                Cell::Number(info.shards_total.saturating_sub(info.shards_failed))
            }
            "failed_shards" => Cell::Number(info.shards_failed),
            _ => Cell::Number(info.shards_total),
        })
    })
}
