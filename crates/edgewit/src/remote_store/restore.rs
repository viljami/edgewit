//! `POST /_remotestore/_restore` (ADR 0142): brings indices back from the repositories they are kept in. By default the
//! primaries whose node is gone start again on another node; with `restore_all_shards` every shard of a closed index
//! is replaced by what the repositories hold, and the index opens.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/remote-store/index/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::{
    ClusterState, Command,
    state::{ShardState, restore},
};
use edgewit_core::{
    catalog::{Catalog, IndexMeta, with_hidden},
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::{Value, json};

use crate::{cluster::Cluster, error::OpenSearchError, indices::blocking, params, render};

const PARAMS: &[&str] = &[
    "cluster_manager_timeout",
    "restore_all_shards",
    "wait_for_completion",
];

/// Handles `POST /_remotestore/_restore`.
///
/// # Errors
///
/// 400 for a bad parameter or body; 500 when all shards of an open index are to be restored; 503 when the cluster
/// does not accept the change.
#[utoipa::path(
    post,
    path = "/_remotestore/_restore",
    responses((status = 200, description = "The indices restored, and their shards.", content_type = "application/json"))
)]
pub async fn restore(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    params::boolean(&query, "wait_for_completion")?;
    let all = params::boolean(&query, "restore_all_shards")?.unwrap_or(false);
    let expressions = parse(&body).map_err(OpenSearchError::from)?;
    let indices = select(engine.catalog(), &expressions);
    if all {
        check_closed(&indices).map_err(OpenSearchError::from)?;
    }
    let remote = indices.iter().filter(|meta| is_remote(meta));
    let remote: Vec<IndexMeta> = remote.cloned().collect();
    if let Some(cluster) = &cluster {
        propose(cluster, &remote, all)
            .await
            .map_err(OpenSearchError::from)?;
    }
    if all {
        let alone = cluster.is_none();
        blocking(move || {
            for meta in &remote {
                if alone {
                    engine.restore(meta)?;
                }
                engine.open(&meta.name)?;
            }
            Ok(())
        })
        .await?;
    }
    Ok(render::json(&answer(&indices), pretty))
}

fn is_remote(meta: &IndexMeta) -> bool {
    meta.settings.remote_store.is_some()
}

/// The index expressions a body names under `indices`: a list, or one string with commas.
fn parse(body: &[u8]) -> Result<Vec<String>, IndexError> {
    let missing = || IndexError::validation("indices are missing");
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(missing());
    }
    let body: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("failed to parse the request body: {err}")))?;
    let Value::Object(fields) = body else {
        return Err(missing());
    };
    if let Some(unknown) = fields.keys().find(|name| *name != "indices") {
        return Err(IndexError::illegal_argument(format!(
            "Unknown parameter {unknown}"
        )));
    }
    let names: Vec<String> = match fields.get("indices") {
        None => Vec::new(),
        Some(Value::String(names)) => names.split(',').map(str::to_owned).collect(),
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| {
                name.as_str()
                    .map_or_else(|| name.to_string(), str::to_owned)
            })
            .collect(),
        Some(_) => {
            return Err(IndexError::illegal_argument(
                "malformed indices section, should be an array of strings",
            ));
        }
    };
    if names.is_empty() {
        return Err(missing());
    }
    Ok(names)
}

/// The indices `expressions` name, open or closed, hidden ones too, by name. One that names nothing is left out.
fn select(catalog: &Catalog, expressions: &[String]) -> Vec<IndexMeta> {
    let single = expressions.iter().filter(|part| !part.contains(','));
    let expression: Vec<String> = single.map(|part| with_hidden(part)).collect();
    let names = catalog
        .known(&expression.join(","))
        .and_then(|known| catalog.resolve(&known).ok())
        .unwrap_or_default();
    names.iter().filter_map(|name| catalog.get(name)).collect()
}

/// Refuses to replace every shard of an open index.
fn check_closed(indices: &[IndexMeta]) -> Result<(), IndexError> {
    match indices.iter().find(|meta| !meta.closed) {
        Some(open) => Err(IndexError::of(
            ErrorKind::IllegalStateException,
            format!(
                "cannot restore index [{}] because an open index with same name/uuid already exists in the cluster. \
                 Close the existing index.",
                open.name
            ),
        )),
        None => Ok(()),
    }
}

/// Makes the primaries of `indices` start from their repositories: `all`, or those without a live node.
async fn propose(cluster: &Cluster, indices: &[IndexMeta], all: bool) -> Result<(), IndexError> {
    let state = cluster.state();
    let restored = indices.iter().filter(|meta| all || is_red(&state, meta));
    let restored: Vec<String> = restored.map(|meta| meta.uuid.clone()).collect();
    if restored.is_empty() {
        return Ok(());
    }
    if !state.all_have(restore::SINCE) {
        return Err(IndexError::illegal_argument(
            "every node must run the same version to restore from a remote store",
        ));
    }
    let command = Command::Restore(restore::Restore {
        indices: restored,
        all,
    });
    let committed = cluster.propose(command).await;
    committed
        .map(drop)
        .map_err(|reason| IndexError::of(ErrorKind::ClusterBlockException, reason))
}

/// Whether a primary of `meta` has no live node.
fn is_red(state: &ClusterState, meta: &IndexMeta) -> bool {
    (0..meta.settings.number_of_shards)
        .any(|shard| state.shard(&meta.uuid, shard) == ShardState::Unassigned)
}

/// OpenSearch's answer: `indices`, and all their shards.
fn answer(indices: &[IndexMeta]) -> Value {
    let names: Vec<&str> = indices.iter().map(|meta| meta.name.as_str()).collect();
    let shards: u32 = indices
        .iter()
        .map(|meta| meta.settings.number_of_shards)
        .sum();
    json!({
        "remote_store": {
            "snapshot": "remote_store",
            "indices": names,
            "shards": {"total": shards, "failed": 0, "successful": shards},
        }
    })
}

#[cfg(test)]
mod tests;
