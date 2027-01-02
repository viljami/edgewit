//! Index tiers (ADR 0517): `POST /{index}/_tier/warm` moves a remote-backed index to the nodes with the `warm` role,
//! `POST /{index}/_tier/hot` back to those with `data`, `POST /_tier/_cancel/{index}` calls a move off and
//! `GET /{index}/_tier` says how far it is. They run on the cluster manager, which notes when an index arrives
//! ([`crate::cluster`]); the allocation moves the copies ([`edgewit_cluster::state::tier`]).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/tiering/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_cluster::{ClusterState, state::tier::Tier};
use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    data_stream,
    error::IndexError,
    settings::IndexSettings,
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
    state::AppState,
};

pub mod rules;

/// The parameters of a change.
const PARAMS: &[&str] = &["timeout", "master_timeout", "cluster_manager_timeout"];

/// The state OpenSearch shows of every move.
pub(crate) const RUNNING: &str = "RUNNING_SHARD_RELOCATION";

type Parameters = Query<Vec<(String, String)>>;

/// The nodes that an index with `settings` was moved to.
pub(crate) fn of(settings: &IndexSettings) -> Option<Tier> {
    settings.tiering.map(|tiering| {
        if tiering.is_warm() {
            Tier::Warm
        } else {
            Tier::Hot
        }
    })
}

/// The state of the cluster, or of this node alone.
pub(crate) async fn cluster_state(state: &AppState) -> Result<Arc<ClusterState>, Response> {
    match &state.cluster {
        Some(cluster) => Ok(cluster.state()),
        None => Ok(Arc::new(
            crate::explain::alone(&state.engine, &state.node).await?,
        )),
    }
}

/// The index, open and only one, that a request calls `name`.
fn resolve(catalog: &Catalog, name: &str) -> Result<IndexMeta, IndexError> {
    let found = if name.contains('*') || name == "_all" {
        Err(IndexError::not_found(name))
    } else {
        catalog.single_index(name)
    };
    let found = found.and_then(|name| {
        let meta = catalog.get(&name);
        meta.ok_or_else(|| IndexError::not_found(&name))
    });
    match found {
        Ok(meta) if !meta.closed => Ok(meta),
        Ok(meta) => Err(IndexError::closed(&meta.name, &meta.uuid)),
        Err(missing) => Err(missing),
    }
    .map_err(|cause| {
        IndexError::illegal_argument(format!("Failed to resolve index: {name}"))
            .with_caused_by(cause)
    })
}

/// Refuses a change of anything but one index that is not a system's. `what` begins the reason.
fn check_name(name: &str, what: &str) -> Result<(), IndexError> {
    if name.split(',').filter(|name| !name.is_empty()).count() != 1 {
        let reason = format!("{what} should contain exactly one index");
        return Err(IndexError::illegal_argument(reason));
    }
    if name.starts_with('.') && !name.starts_with(data_stream::PREFIX) {
        let reason = "Index is blocklisted for migrations";
        return Err(IndexError::illegal_argument(reason));
    }
    Ok(())
}

/// Handles `POST /{index}/_tier/warm`: moves an index to the nodes with the `warm` role.
///
/// # Errors
///
/// 400 for a missing index, one that is not remote-backed, not on the hot nodes or red, without a warm node or room on
/// them, 429 when too many indices move.
#[utoipa::path(
    post,
    path = "/{index}/_tier/warm",
    params(("index" = String, Path, description = "The name of an index, or an alias of one.")),
    responses(
        (status = 200, description = "`acknowledged`: the move started.", content_type = "application/json"),
        (status = 400, description = "An index that cannot move there."),
        (status = 429, description = "Too many indices move already."),
    )
)]
pub async fn warm(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    start(&state, &index, Tier::Warm, (&uri, &query)).await
}

/// Handles `POST /{index}/_tier/hot`: moves an index back to the nodes with the `data` role.
///
/// # Errors
///
/// As [`warm`].
#[utoipa::path(
    post,
    path = "/{index}/_tier/hot",
    params(("index" = String, Path, description = "The name of an index, or an alias of one.")),
    responses(
        (status = 200, description = "`acknowledged`: the move started.", content_type = "application/json"),
        (status = 400, description = "An index that cannot move there."),
        (status = 429, description = "Too many indices move already."),
    )
)]
pub async fn hot(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    start(&state, &index, Tier::Hot, (&uri, &query)).await
}

async fn start(
    state: &AppState,
    index: &str,
    to: Tier,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), index)?;
    let (from, tier) = match to {
        Tier::Warm => ("hot", "warm"),
        Tier::Hot => ("warm", "hot"),
    };
    check_name(index, &format!("{from} to {tier} tiering request"))
        .map_err(OpenSearchError::from)?;
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let catalog = Arc::clone(state.engine.catalog());
    let meta = resolve(&catalog, index).map_err(OpenSearchError::from)?;
    let is_on_its_way = meta.settings.tier().is_moving() && of(&meta.settings) == Some(to);
    if !is_on_its_way {
        let cluster = cluster_state(state).await?;
        let move_ = rules::Move {
            meta: &meta,
            to,
            state: &cluster,
            indices: &catalog.list(),
        };
        move_.check(&state.node.settings)?;
        if move_.may_lack_room()
            && let Some(nodes) = &state.cluster
        {
            let sizes = crate::cluster::shards::gather(nodes, Arc::clone(&state.engine)).await?;
            move_.check_room(|uuid, shard, node| {
                let copy = (uuid.to_owned(), shard, node.to_owned());
                sizes.get(&copy).map_or(0, |figures| figures.bytes)
            })?;
        }
        let is_alone = state.cluster.is_none();
        blocking(move || {
            catalog.update(&[meta.name], |meta| {
                let now = edgewit_core::search::now();
                meta.settings.start_moving(to == Tier::Warm, now);
                if is_alone {
                    meta.settings.arrive();
                }
                Ok(())
            })
        })
        .await?;
    }
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}

/// Handles `POST /_tier/_cancel/{index}`: calls the move of an index off, which goes back to where it was.
///
/// # Errors
///
/// 400 for an index that is not moving.
#[utoipa::path(
    post,
    path = "/_tier/_cancel/{index}",
    params(("index" = String, Path, description = "The name of an index, or an alias of one.")),
    responses(
        (status = 200, description = "`acknowledged`: the index goes back.", content_type = "application/json"),
        (status = 400, description = "An index that is not moving."),
    )
)]
pub async fn cancel(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    check_name(&index, "Cancel tiering request").map_err(OpenSearchError::from)?;
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let catalog = Arc::clone(state.engine.catalog());
    blocking(move || {
        let moving = resolve(&catalog, &index)
            .ok()
            .filter(|meta| meta.settings.tier().is_moving());
        let Some(meta) = moving else {
            return Err(IndexError::illegal_argument(format!(
                "Index [{index}] is not currently undergoing tiering operation"
            )));
        };
        catalog.update(&[meta.name], |meta| {
            meta.settings.stop_moving();
            Ok(())
        })
    })
    .await?;
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}

/// Handles `GET /{index}/_tier`: how far an index is that moves to another tier.
///
/// # Errors
///
/// 400 for a missing index or one that is not moving.
#[utoipa::path(
    get,
    path = "/{index}/_tier",
    params(("index" = String, Path, description = "The name of an index, or an alias of one.")),
    responses(
        (status = 200, description = "`tiering_status`, with the number of copies that are there, on their way and still to go.", content_type = "application/json"),
        (status = 400, description = "An index that is not moving."),
    )
)]
pub async fn status(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    if index.contains(',') {
        let reason = "request should contain single index";
        return Err(OpenSearchError::illegal_argument(reason).into());
    }
    params::check(
        &uri,
        &query,
        &[
            "detailed",
            "master_timeout",
            "cluster_manager_timeout",
            "local",
        ],
    )?;
    let pretty = render::is_pretty(&query)?;
    // OpenSearch takes any other value for no.
    let detailed = matches!(params::last(&query, "detailed"), Some("" | "true"));
    let meta = resolve(state.engine.catalog(), &index).map_err(OpenSearchError::from)?;
    let cluster = cluster_state(&state).await?;
    let shown = described(&meta, &cluster, detailed).ok_or_else(|| {
        OpenSearchError::illegal_argument(format!("Index [{index}] has no active migrations"))
    })?;
    Ok(render::json(&json!({ "tiering_status": shown }), pretty))
}

/// How far the move of `meta` is, or `None` when it is not moving.
fn described(meta: &IndexMeta, cluster: &ClusterState, detailed: bool) -> Option<Value> {
    let tiering = meta.settings.tiering?;
    let state = tiering.state;
    if !state.is_moving() {
        return None;
    }
    let progress = cluster.tiering(&meta.uuid).unwrap_or_default();
    let (succeeded, running) = (progress.succeeded, progress.running.len());
    let mut shards = json!({
        "running": running,
        "total": succeeded + running + progress.pending,
        "pending": progress.pending,
        "succeeded": succeeded,
    });
    if detailed && running > 0 {
        let moving = progress.running.iter().map(
            |moving| json!({ "source_shard_id": moving.shard, "relocating_node_id": moving.to }),
        );
        shards["shard_relocation_status"] = moving.collect();
    }
    Some(json!({
        "index": meta.name,
        "state": RUNNING,
        "source": state.source().name(),
        "target": state.target().name(),
        "start_time": tiering.started_ms,
        "shard_level_status": shards,
    }))
}

#[cfg(test)]
mod tests;
