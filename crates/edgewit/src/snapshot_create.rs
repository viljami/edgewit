//! A new snapshot (ADR 0025, ADR 0066). It is taken in three steps: `start` writes the snapshot's description
//! marked in progress, so every node sees it running; `shards` writes the primaries of the indices it names; `finish`
//! counts the shards written and clears the mark. Without `wait_for_completion` the answer comes after `start` and
//! the other two steps run in the background.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/create-snapshot/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Uri},
    response::Response,
};
use edgewit_core::snapshot::store::Store;
use edgewit_core::{
    catalog::{IndexMeta, glob_matches},
    engine::Engine,
    error::{ErrorKind, IndexError},
    snapshot::{self, layout},
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    indices::blocking,
    node::Node,
    params, render,
    snapshots::{describe, now, validate_name},
};

/// In a cluster, which step of a snapshot this node does: `start`, `shards` or `info` (the finish). Without it a node
/// does them all, as a single node does.
pub const PART: &str = "x-edgewit-snapshot-part";

const PARAMS: &[&str] = &[
    "cluster_manager_timeout",
    "master_timeout",
    "wait_for_completion",
    "verbose",
];

/// Handles `PUT /_snapshot/{repository}/{snapshot}`: copies the indices the body names (all by default) into the
/// repository. With `wait_for_completion=true` the answer is the finished snapshot; otherwise it is `accepted` and
/// the snapshot is `IN_PROGRESS` until its shards are written.
///
/// # Errors
///
/// 400 for a bad parameter or name, or a snapshot that exists; 404 for a missing repository or index.
#[utoipa::path(
    put,
    path = "/_snapshot/{repository}/{snapshot}",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "The new snapshot's name."),
    ),
    responses((status = 200, description = "The snapshot, or `accepted`."))
)]
pub async fn create(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path((repository, name)): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let wait = params::boolean(&query, "wait_for_completion")?.unwrap_or(false);
    let part = headers
        .get(PART)
        .and_then(|part| part.to_str().ok())
        .map(str::to_owned);
    let body: Value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            OpenSearchError::from(IndexError::parse("failed to parse the request body"))
        })?
    };
    let info = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        match part.as_deref() {
            Some("start") => start(&engine, &node, &location, &repository, &name, &body).map(Some),
            Some("shards") => shards(&engine, &location, &repository, &name).map(|()| None),
            Some("info") => finish(&location, &repository, &name),
            _ => {
                let info = start(&engine, &node, &location, &repository, &name, &body)?;
                if wait {
                    return complete(&engine, &location, &repository, &name);
                }
                tokio::task::spawn_blocking(move || {
                    if let Err(err) = complete(&engine, &location, &repository, &name) {
                        tracing::warn!(repository, snapshot = name, error = %err.reason, "snapshot failed");
                    }
                });
                Ok(Some(info))
            }
        }
    })
    .await?;
    let answer = match info {
        Some(info) if wait && !info.in_progress => json!({"snapshot": describe(&info)}),
        _ => json!({"accepted": true}),
    };
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_snapshot/{repository}/{snapshot}`, as `PUT`.
///
/// # Errors
///
/// As [`create`].
#[utoipa::path(
    post,
    path = "/_snapshot/{repository}/{snapshot}",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "The new snapshot's name."),
    ),
    responses((status = 200, description = "The snapshot, or `accepted`."))
)]
pub async fn create_post(
    state: State<Arc<Engine>>,
    node: State<Arc<Node>>,
    path: Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    query: Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    create(state, node, path, uri, headers, query, body).await
}

/// Writes the description of a new snapshot of the indices `body` names, marked in progress, and the global state
/// unless `include_global_state` is false.
fn start(
    engine: &Engine,
    node: &Node,
    location: &dyn Store,
    repository: &str,
    name: &str,
    body: &Value,
) -> Result<layout::Info, IndexError> {
    validate_name(repository, name)?;
    if layout::exists(location, name) {
        return Err(IndexError::of(
            ErrorKind::InvalidSnapshotNameException,
            format!(
                "[{repository}:{name}] Invalid snapshot name [{name}], snapshot with the same name already exists"
            ),
        ));
    }
    let indices = selected(engine, body)?;
    let include_global_state = flag(body, "include_global_state", true)?;
    // Edgewit takes every shard of a snapshot, so a partial snapshot is a whole one; the flag is only checked.
    flag(body, "partial", false)?;
    let metadata = user_metadata(body)?;
    if include_global_state {
        crate::global_state::save(&node.data_dir, location, name)?;
    }
    let started = now();
    let info = layout::Info {
        snapshot: name.to_owned(),
        uuid: edgewit_core::id::generate()?,
        indices: indices
            .iter()
            .map(|meta| (meta.name.clone(), layout::Index::of(meta)))
            .collect(),
        include_global_state,
        metadata,
        start_time_in_millis: started,
        end_time_in_millis: started,
        shards_total: indices
            .iter()
            .map(|meta| u64::from(meta.settings.number_of_shards))
            .sum(),
        shards_failed: 0,
        in_progress: true,
    };
    layout::write_info(location, &info)?;
    Ok(info)
}

/// Writes this node's primaries of the indices the running snapshot `name` names. It stops when the snapshot was
/// deleted meanwhile.
fn shards(
    engine: &Engine,
    location: &dyn Store,
    repository: &str,
    name: &str,
) -> Result<(), IndexError> {
    let info = layout::read_info(location, repository, name)?;
    let catalog = engine.catalog();
    for index in info.indices.keys() {
        if !layout::exists(location, name) {
            break;
        }
        if let Some(meta) = catalog.get(index) {
            snapshot::write_primaries(engine, location, name, &[meta])?;
        }
    }
    Ok(())
}

/// Counts the shards of the running snapshot `name` written, and clears its mark. A snapshot deleted meanwhile
/// leaves nothing behind.
fn finish(
    location: &dyn Store,
    repository: &str,
    name: &str,
) -> Result<Option<layout::Info>, IndexError> {
    let Ok(mut info) = layout::read_info(location, repository, name) else {
        layout::discard(location, name)?;
        return Ok(None);
    };
    info.shards_failed = 0;
    for (index, meta) in &info.indices {
        for number in 0..meta.shards {
            if !layout::has_shard(location, name, index, number) {
                info.shards_failed += 1;
            }
        }
    }
    info.end_time_in_millis = now();
    info.in_progress = false;
    layout::write_info(location, &info)?;
    Ok(Some(info))
}

/// The two steps after `start`, as one node does them.
fn complete(
    engine: &Engine,
    location: &dyn Store,
    repository: &str,
    name: &str,
) -> Result<Option<layout::Info>, IndexError> {
    let written = shards(engine, location, repository, name);
    let info = finish(location, repository, name)?;
    written.map(|()| info)
}

/// The indices a snapshot body's `indices` names (every one when it names none).
fn selected(engine: &Engine, body: &Value) -> Result<Vec<IndexMeta>, IndexError> {
    let expr = match &body["indices"] {
        Value::String(list) if !list.is_empty() => list.clone(),
        Value::Array(list) if !list.is_empty() => list
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        _ => "_all".to_owned(),
    };
    let ignore_unavailable = flag(body, "ignore_unavailable", false)?;
    let catalog = engine.catalog();
    let hidden = match &body["expand_wildcards"] {
        Value::String(states) => edgewit_core::catalog::asks_for_hidden(states)?,
        _ => true,
    };
    let expr = if hidden {
        edgewit_core::catalog::with_hidden(&expr)
    } else {
        expr
    };
    let mut names = Vec::new();
    for part in expr.split(',') {
        match catalog.resolve(part) {
            Ok(found) => names.extend(found),
            Err(_) if ignore_unavailable => {}
            Err(err) => return Err(err),
        }
    }
    names.sort();
    names.dedup();
    // As in OpenSearch, a stream is in the snapshot only when it is selected by its own name.
    let by_stream = |meta: &IndexMeta| {
        meta.stream()
            .is_some_and(|stream| expr.split(',').any(|part| glob_matches(part, stream)))
    };
    let metas = names.iter().filter_map(|name| catalog.get(name));
    Ok(metas
        .map(|meta| IndexMeta {
            data_stream: meta.data_stream.clone().filter(|_| by_stream(&meta)),
            ..meta
        })
        .collect())
}

/// The boolean `name` of a snapshot request body, `true` or `false` either as a boolean or as a string, as OpenSearch
/// reads it; `default` when it is missing or `null`.
///
/// # Errors
///
/// An `illegal_argument_exception` for any other value.
pub(crate) fn flag(body: &Value, name: &str, default: bool) -> Result<bool, IndexError> {
    match &body[name] {
        Value::Null => Ok(default),
        Value::Bool(value) => Ok(*value),
        Value::String(text) if text == "true" => Ok(true),
        Value::String(text) if text == "false" => Ok(false),
        _ => Err(IndexError::of(
            ErrorKind::IllegalArgumentException,
            format!("Could not convert [{name}] to boolean"),
        )),
    }
}

/// The user `metadata` of a snapshot request: an object of at most 1024 bytes as JSON.
///
/// # Errors
///
/// An `illegal_argument_exception` for a value that is no object, an `action_request_validation_exception` for one
/// that is too large.
fn user_metadata(body: &Value) -> Result<Option<serde_json::Map<String, Value>>, IndexError> {
    match &body["metadata"] {
        Value::Null => Ok(None),
        Value::Object(metadata) => {
            let size = Value::Object(metadata.clone()).to_string().len();
            if size > 1024 {
                return Err(IndexError::validation(&format!(
                    "metadata must be smaller than 1024 bytes, but was [{size}]"
                )));
            }
            Ok(Some(metadata.clone()))
        }
        _ => Err(IndexError::of(
            ErrorKind::IllegalArgumentException,
            "malformed metadata, should be an object".to_owned(),
        )),
    }
}
