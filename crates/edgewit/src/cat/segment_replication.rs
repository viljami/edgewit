//! `GET /_cat/segment_replication[/{index}]`: how far each replica of an index with segment replication (ADR 0100) is
//! behind its primary.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-segment-replication/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::{Member, state::ShardState};
use edgewit_core::{catalog::IndexMeta, engine::Engine};

use super::{PARAMS, answer, cluster::host_of};
use crate::{
    cluster::{
        Cluster,
        segments::lag::{Lag, gather},
    },
    error::OpenSearchError,
    params,
};

const COLUMNS: [&str; 8] = [
    "shardId",
    "target_node",
    "target_host",
    "checkpoints_behind",
    "bytes_behind",
    "current_lag",
    "last_completed_lag",
    "rejected_requests",
];

type Params = Query<Vec<(String, String)>>;
type States = (State<Arc<Engine>>, State<Option<Arc<Cluster>>>);

/// Handles `GET /_cat/segment_replication`: a row for each replica that copies its primary's segments.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/segment_replication", responses((status = 200, description = "How far each segment replica is behind.")))]
pub async fn all(states: States, uri: Uri, Query(query): Params) -> Result<Response, Response> {
    rows(states, "_all", &uri, &query).await
}

/// Handles `GET /_cat/segment_replication/{index}`.
///
/// # Errors
///
/// As [`all`], and a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/_cat/segment_replication/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "How far each segment replica is behind."))
)]
pub async fn some(
    states: States,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    rows(states, &index, &uri, &query).await
}

async fn rows(
    (State(engine), State(cluster)): States,
    expr: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    const ALLOWED: [&str; 5] = ["active_only", "bytes", "detailed", "shards", "time"];
    params::check(uri, query, &[PARAMS, &ALLOWED].concat())?;
    if params::boolean(query, "detailed")?.unwrap_or(false) {
        let refused = "Edgewit does not support [detailed] for _cat/segment_replication";
        return Err(OpenSearchError::illegal_argument(refused).into());
    }
    let active_only = params::boolean(query, "active_only")?.unwrap_or(false);
    let shards: Option<Vec<&str>> =
        params::last(query, "shards").map(|shards| shards.split(',').collect());
    let catalog = engine.catalog();
    let names = catalog.resolve(expr).map_err(OpenSearchError::from)?;
    let mut metas: Vec<IndexMeta> = names.iter().filter_map(|name| catalog.get(name)).collect();
    metas.retain(|meta| meta.settings.segment_replication && !meta.closed);
    metas.sort_by(|a, b| a.name.cmp(&b.name));

    let (state, lags) = match &cluster {
        Some(cluster) => (cluster.state(), gather(cluster).await),
        None => Default::default(),
    };
    let mut rows: Vec<(String, &Member, Lag)> = Vec::new();
    for meta in &metas {
        for number in 0..meta.settings.number_of_shards {
            if shards
                .as_ref()
                .is_some_and(|shards| !shards.contains(&number.to_string().as_str()))
            {
                continue;
            }
            for replica in state.replicas(&meta.uuid, number) {
                let ShardState::Started(member) = replica else {
                    continue;
                };
                let lag = lags.get(&(meta.uuid.clone(), number, member.id.clone()));
                let lag = lag.cloned().unwrap_or_default();
                if !active_only || behind(&lag) {
                    rows.push((format!("[{}][{number}]", meta.name), member, lag));
                }
            }
        }
    }
    let cell = cells(query);
    answer(
        query,
        "segment_replication",
        &COLUMNS,
        &rows,
        |(shard, member, lag), column| Some(cell(shard, member, lag, column)),
    )
}

/// Whether the replica still has a commit of its primary to copy.
fn behind(lag: &Lag) -> bool {
    lag.checkpoints > 0
}

/// The value of a column for a shard's replica, in the units `query` asks for.
fn cells(query: &[(String, String)]) -> impl Fn(&str, &Member, &Lag, &str) -> String + use<> {
    let (bytes, times) = (super::bytes(query), super::times(query));
    move |shard, member, lag, column| match column {
        "shardId" => shard.to_owned(),
        "target_node" => member.name.clone(),
        "target_host" => host_of(&member.http),
        "checkpoints_behind" => lag.checkpoints.to_string(),
        "bytes_behind" => bytes(lag.bytes),
        "current_lag" => times(lag.current_ms),
        "last_completed_lag" => times(lag.last_ms),
        // Edgewit refuses no write because of a replica's lag.
        _ => "0".to_owned(),
    }
}

#[cfg(test)]
mod tests;
