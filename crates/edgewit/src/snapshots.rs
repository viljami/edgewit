//! Snapshot repositories and snapshots (ADR 0025): `fs` repositories under `path.repo`, snapshots of indices into
//! them, and their listing and removal. Restoring is in [`crate::restore`].
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/index/>

use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::snapshot::store::Store;
use edgewit_core::{
    date_render,
    engine::Engine,
    error::{ErrorKind, IndexError},
    snapshot::layout,
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError, indices::blocking, info, node::Node, params, render, snapshot_limit,
};

const REPOSITORY_PARAMS: &[&str] = &[
    "cluster_manager_timeout",
    "master_timeout",
    "timeout",
    "verify",
    "local",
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
    let known = ["cluster_manager_timeout", "master_timeout", "local"];
    params::check(uri, query, &known)?;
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
    let verify = params::boolean(&query, "verify")?.unwrap_or(true);
    let body: Value = serde_json::from_slice(&body)
        .map_err(|_| OpenSearchError::from(IndexError::parse("request body is required")))?;
    blocking(move || engine.repositories().register(&name, &body, verify)).await?;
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
        find(&engine, &location, &repository, &names, ignore_unavailable)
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
    State(node): State<Arc<Node>>,
    Path((repository, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["cluster_manager_timeout", "master_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || {
        let (_, location) = engine.repositories().get(&repository)?;
        if engine.repositories().is_read_only(&repository)? {
            find(&engine, &location, &repository, &names, false)?;
            engine
                .repositories()
                .check_writable(&repository, "delete snapshot from a")?;
        }
        engine.check_unused(&repository, &names)?;
        if let Some(name) = names
            .split(',')
            .find(|name| layout::exists(&location, name))
        {
            snapshot_limit::check(&engine, &node, &repository, name)?;
        }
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
    engine: &Engine,
    location: &dyn Store,
    repository: &str,
    names: &str,
    ignore_unavailable: bool,
) -> Result<Vec<layout::Info>, IndexError> {
    let all = engine.repositories().snapshots(location, repository)?;
    let mut found: Vec<layout::Info> = Vec::new();
    for pattern in names.split(',') {
        let pattern = if pattern == "_all" { "*" } else { pattern };
        let matching: Vec<_> = all
            .iter()
            .filter(|info| edgewit_core::catalog::glob_matches(pattern, &info.snapshot))
            .collect();
        if matching.is_empty() && !pattern.contains('*') && !ignore_unavailable {
            return Err(layout::missing(repository, pattern));
        }
        for info in matching {
            if !found.contains(info) {
                found.push(info.clone());
            }
        }
    }
    Ok(found)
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
pub(crate) fn describe(info: &layout::Info) -> Value {
    let time = |millis: u64| {
        date_render::render(
            "strict_date_time",
            i64::try_from(millis).unwrap_or(i64::MAX),
        )
    };
    let streams: BTreeSet<&str> = info
        .indices
        .values()
        .filter_map(|index| Some(index.data_stream.as_ref()?.stream.as_str()))
        .collect();
    let mut described = json!({
        "snapshot": info.snapshot,
        "uuid": info.uuid,
        "version": info::OPENSEARCH_VERSION,
        "indices": info.indices.keys().collect::<Vec<_>>(),
        "data_streams": streams,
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
    });
    if let (Some(metadata), Some(fields)) = (&info.metadata, described.as_object_mut()) {
        fields.insert("metadata".to_owned(), Value::Object(metadata.clone()));
    }
    // A running snapshot has no end yet, and no shard counted, as OpenSearch shows it.
    if info.in_progress
        && let Some(fields) = described.as_object_mut()
    {
        for field in ["end_time", "end_time_in_millis", "duration_in_millis"] {
            fields.remove(field);
        }
        fields.insert(
            "shards".to_owned(),
            json!({"total": 0, "failed": 0, "successful": 0}),
        );
    }
    described
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
