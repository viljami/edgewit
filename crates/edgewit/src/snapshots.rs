//! Snapshot repositories and snapshots (ADR 0025): `fs` repositories under `path.repo`, snapshots of indices into
//! them, and their listing and removal. Restoring is in [`crate::restore`].
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/index/>

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    date_render,
    engine::Engine,
    error::{ErrorKind, IndexError},
    snapshot::{self, layout},
};
use serde_json::{Map, Value, json};

use crate::{error::OpenSearchError, indices::blocking, info, params, render};

/// In a cluster, which part of a snapshot this node does: `shards` writes its primaries, `info` describes the
/// snapshot once every node wrote its part. Without it a node does both, as a single node does.
pub const PART: &str = "x-edgewit-snapshot-part";

const REPOSITORY_PARAMS: &[&str] = &[
    "cluster_manager_timeout",
    "master_timeout",
    "timeout",
    "verify",
    "local",
];
const SNAPSHOT_PARAMS: &[&str] = &[
    "cluster_manager_timeout",
    "master_timeout",
    "wait_for_completion",
    "verbose",
];

/// Handles `GET /_snapshot`: every repository.
///
/// # Errors
///
/// 400 for a bad parameter.
#[utoipa::path(get, path = "/_snapshot", responses((status = 200, description = "Each repository's type and settings.")))]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    repositories(engine, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_snapshot/{repository}`: the repositories a comma list of names or `*` patterns names.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository.
#[utoipa::path(
    get,
    path = "/_snapshot/{repository}",
    params(("repository" = String, Path, description = "Repository names, `*` patterns or `_all`.")),
    responses((status = 200, description = "Each repository's type and settings."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    repositories(engine, names, &uri, &query).await
}

async fn repositories(
    engine: Arc<Engine>,
    names: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, REPOSITORY_PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let found = blocking(move || {
        let all = engine.repositories().all()?;
        let mut found = Map::new();
        for pattern in names.split(',') {
            let pattern = if pattern == "_all" { "*" } else { pattern };
            let matching: Vec<_> = all
                .iter()
                .filter(|(name, _)| edgewit_core::catalog::glob_matches(pattern, name))
                .collect();
            if matching.is_empty() && !pattern.contains('*') {
                return Err(IndexError::of(
                    ErrorKind::RepositoryMissingException,
                    format!("[{pattern}] missing"),
                ));
            }
            for (name, repository) in matching {
                found.insert(name.clone(), json!(repository));
            }
        }
        Ok(found)
    })
    .await?;
    Ok(render::json(&Value::Object(found), pretty))
}

/// Handles `PUT /_snapshot/{repository}`: registers an `fs` repository whose `location` is inside `path.repo`.
///
/// # Errors
///
/// 400 for a bad parameter or body, 500 for a location outside `path.repo` or another type than `fs`.
#[utoipa::path(
    put,
    path = "/_snapshot/{repository}",
    params(("repository" = String, Path, description = "The repository's name.")),
    responses((status = 200, description = "Acknowledged."))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, REPOSITORY_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let body: Value = serde_json::from_slice(&body)
        .map_err(|_| OpenSearchError::from(IndexError::parse("request body is required")))?;
    blocking(move || engine.repositories().put(&name, &body)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `POST /_snapshot/{repository}`, as `PUT`.
///
/// # Errors
///
/// As [`put`].
#[utoipa::path(
    post,
    path = "/_snapshot/{repository}",
    params(("repository" = String, Path, description = "The repository's name.")),
    responses((status = 200, description = "Acknowledged."))
)]
pub async fn post(
    state: State<Arc<Engine>>,
    name: Path<String>,
    uri: Uri,
    query: Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    put(state, name, uri, query, body).await
}

/// Handles `DELETE /_snapshot/{repository}`: unregisters the repositories; their snapshots stay on disk.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository.
#[utoipa::path(
    delete,
    path = "/_snapshot/{repository}",
    params(("repository" = String, Path, description = "Repository names or `*` patterns.")),
    responses((status = 200, description = "Acknowledged."))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, REPOSITORY_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || engine.repositories().delete(&names)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `PUT /_snapshot/{repository}/{snapshot}`: copies the indices the body names (all by default) into the
/// repository. The copy is done when the answer comes, whatever `wait_for_completion` says.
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
    Path((repository, name)): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, SNAPSHOT_PARAMS)?;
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
        validate_name(&repository, &name)?;
        if part.as_deref() != Some("shards") && layout::exists(&location, &name) {
            return Err(IndexError::of(
                ErrorKind::InvalidSnapshotNameException,
                format!("[{repository}:{name}] Invalid snapshot name [{name}], snapshot with the same name already exists"),
            ));
        }
        let started = now();
        let indices = selected(&engine, &body)?;
        if part.as_deref() != Some("info") {
            snapshot::write_primaries(&engine, &location, &name, &indices)?;
        }
        if part.as_deref() == Some("shards") {
            return Ok(None);
        }
        let mut info = layout::Info {
            snapshot: name.clone(),
            uuid: edgewit_core::id::generate()?,
            indices: indices
                .iter()
                .map(|meta| {
                    let index = layout::Index { body: snapshot::create_body(meta), shards: meta.settings.number_of_shards };
                    (meta.name.clone(), index)
                })
                .collect(),
            include_global_state: body["include_global_state"].as_bool().unwrap_or(true),
            start_time_in_millis: started,
            end_time_in_millis: now(),
            shards_total: 0,
            shards_failed: 0,
        };
        for meta in &indices {
            for number in 0..meta.settings.number_of_shards {
                info.shards_total += 1;
                if !layout::has_shard(&location, &name, &meta.name, number) {
                    info.shards_failed += 1;
                }
            }
        }
        layout::write_info(&location, &info)?;
        Ok(Some(info))
    })
    .await?;
    let answer = match info {
        Some(info) if wait => json!({"snapshot": describe(&info)}),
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
    path: Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    query: Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    create(state, path, uri, headers, query, body).await
}

/// Handles `GET /_snapshot/{repository}/{snapshot}`: the snapshots a comma list of names, `*` patterns or `_all`
/// names.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository or snapshot.
#[utoipa::path(
    get,
    path = "/_snapshot/{repository}/{snapshot}",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "Snapshot names, `*` patterns or `_all`."),
    ),
    responses((status = 200, description = "`snapshots`: each one described."))
)]
pub async fn get_snapshots(
    State(engine): State<Arc<Engine>>,
    Path((repository, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[
            "cluster_manager_timeout",
            "master_timeout",
            "verbose",
            "ignore_unavailable",
        ],
    )?;
    let pretty = render::is_pretty(&query)?;
    let ignore_unavailable = params::boolean(&query, "ignore_unavailable")?.unwrap_or(false);
    let infos = blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        find(&location, &repository, &names, ignore_unavailable)
    })
    .await?;
    let snapshots: Vec<Value> = infos.iter().map(describe).collect();
    Ok(render::json(&json!({"snapshots": snapshots}), pretty))
}

/// Handles `DELETE /_snapshot/{repository}/{snapshot}`: removes the snapshots and their files.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing repository or snapshot.
#[utoipa::path(
    delete,
    path = "/_snapshot/{repository}/{snapshot}",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "A comma list of snapshot names."),
    ),
    responses((status = 200, description = "Acknowledged."))
)]
pub async fn delete_snapshot(
    State(engine): State<Arc<Engine>>,
    Path((repository, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["cluster_manager_timeout", "master_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        for name in names.split(',') {
            layout::delete(&location, &repository, name)?;
        }
        Ok(())
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// The snapshots of `repository` at `location` that a comma list of names, `*` patterns or `_all` names.
///
/// # Errors
///
/// `snapshot_missing_exception` for a name that matches none, unless `ignore_unavailable`; the repository cannot be
/// read.
pub(crate) fn find(
    location: &std::path::Path,
    repository: &str,
    names: &str,
    ignore_unavailable: bool,
) -> Result<Vec<layout::Info>, IndexError> {
    let all = layout::list(location, repository)?;
    let mut found: Vec<layout::Info> = Vec::new();
    for pattern in names.split(',') {
        let pattern = if pattern == "_all" { "*" } else { pattern };
        let matching: Vec<_> = all
            .iter()
            .filter(|info| edgewit_core::catalog::glob_matches(pattern, &info.snapshot))
            .filter(|info| !found.contains(info))
            .cloned()
            .collect();
        if matching.is_empty() && !pattern.contains('*') && !ignore_unavailable {
            return Err(layout::missing(repository, pattern));
        }
        found.extend(matching);
    }
    Ok(found)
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
    let ignore_unavailable = body["ignore_unavailable"].as_bool().unwrap_or(false);
    let catalog = engine.catalog();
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
    Ok(names.iter().filter_map(|name| catalog.get(name)).collect())
}

/// OpenSearch's rules for a snapshot name.
pub(crate) fn validate_name(repository: &str, name: &str) -> Result<(), IndexError> {
    let why = if name.is_empty() {
        Some("cannot be empty")
    } else if name.contains(['#', ' ', ',', '\\', '/', '*', '?', '"', '<', '>', '|']) {
        Some("must not contain the following characters [ , \", *, \\, <, |, ,, >, /, ?]")
    } else if name.starts_with('_') {
        Some("must not start with '_'")
    } else if name.to_lowercase() != name {
        Some("must be lowercase")
    } else {
        None
    };
    match why {
        Some(why) => Err(IndexError::of(
            ErrorKind::InvalidSnapshotNameException,
            format!("[{repository}:{name}] Invalid snapshot name [{name}], {why}"),
        )),
        None => Ok(()),
    }
}

/// A snapshot as OpenSearch describes it.
fn describe(info: &layout::Info) -> Value {
    let time = |millis: u64| {
        date_render::render(
            "strict_date_time",
            i64::try_from(millis).unwrap_or(i64::MAX),
        )
    };
    json!({
        "snapshot": info.snapshot,
        "uuid": info.uuid,
        "version": info::OPENSEARCH_VERSION,
        "indices": info.indices.keys().collect::<Vec<_>>(),
        "data_streams": [],
        "include_global_state": info.include_global_state,
        "state": info.state(),
        "start_time": time(info.start_time_in_millis),
        "start_time_in_millis": info.start_time_in_millis,
        "end_time": time(info.end_time_in_millis),
        "end_time_in_millis": info.end_time_in_millis,
        "duration_in_millis": info.end_time_in_millis.saturating_sub(info.start_time_in_millis),
        "failures": [],
        "shards": {
            "total": info.shards_total,
            "failed": info.shards_failed,
            "successful": info.shards_total - info.shards_failed,
        },
    })
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
