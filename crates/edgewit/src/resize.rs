//! `POST /{index}/_clone/{target}`, `_split` and `_shrink` (ADR 0151): a new index with the settings, mappings and
//! documents of one that takes no writes. The node that takes the request does it all, as it does a restore: it creates
//! the index, copies the documents as `_reindex` does, and then turns on what a copy must not meet: the blocks and the
//! ingest pipelines. Until then the index has a read block, so nobody reads a part of it.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/clone/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/split/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/shrink-index/>

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    if_version::IfVersion,
    progress::Progress,
    reindex::{self, Applied},
    resize::{Action, Request},
    search::request::SearchRequest,
};
use serde_json::{Value, json};

use crate::{
    active_shards::ActiveShards,
    error::OpenSearchError,
    indices::reject_path,
    params, render,
    restore::{self, last},
    state::AppState,
    tasks,
};

/// The action of the task a resize runs as.
const ACTION: &str = "indices:admin/resize";

/// The answer comes once every document is in the new index, so there is nothing left to wait for (ADR 0002).
const PARAMS: &[&str] = &[
    "timeout",
    "master_timeout",
    "cluster_manager_timeout",
    "task_execution_timeout",
    "wait_for_active_shards",
    "wait_for_completion",
    "copy_settings",
];

type Parameters = Query<Vec<(String, String)>>;

/// Handles `POST` and `PUT /{index}/_clone/{target}`: a copy with as many shards.
///
/// # Errors
///
/// Those of [`run`].
#[utoipa::path(
    method(post, put),
    path = "/{index}/_clone/{target}",
    params(
        ("index" = String, Path, description = "The index to copy, with a write block."),
        ("target" = String, Path, description = "The name of the new index."),
    ),
    responses(
        (status = 200, description = "The new index has every document.", content_type = "application/json"),
        (status = 400, description = "A bad body, name or parameter, or `target` exists."),
        (status = 404, description = "No such index."),
        (status = 500, description = "The index takes writes, or a document could not be copied."),
    )
)]
pub async fn clone(
    State(state): State<AppState>,
    Path(names): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    query: Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    run(state, Action::Clone, names, (uri, headers, query), body).await
}

/// Handles `POST` and `PUT /{index}/_split/{target}`: a copy with a multiple of the shards.
///
/// # Errors
///
/// Those of [`run`].
#[utoipa::path(
    method(post, put),
    path = "/{index}/_split/{target}",
    params(
        ("index" = String, Path, description = "The index to split, with a write block."),
        ("target" = String, Path, description = "The name of the new index."),
    ),
    responses(
        (status = 200, description = "The new index has every document.", content_type = "application/json"),
        (status = 400, description = "A bad body, name, parameter or number of shards, or `target` exists."),
        (status = 404, description = "No such index."),
        (status = 500, description = "The index takes writes, or a document could not be copied."),
    )
)]
pub async fn split(
    State(state): State<AppState>,
    Path(names): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    query: Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    run(state, Action::Split, names, (uri, headers, query), body).await
}

/// Handles `POST` and `PUT /{index}/_shrink/{target}`: a copy with a factor of the shards, one by default.
///
/// # Errors
///
/// Those of [`run`].
#[utoipa::path(
    method(post, put),
    path = "/{index}/_shrink/{target}",
    params(
        ("index" = String, Path, description = "The index to shrink, with a write block."),
        ("target" = String, Path, description = "The name of the new index."),
    ),
    responses(
        (status = 200, description = "The new index has every document.", content_type = "application/json"),
        (status = 400, description = "A bad body, name, parameter or number of shards, or `target` exists."),
        (status = 404, description = "No such index."),
        (status = 500, description = "The index takes writes, or a document could not be copied."),
    )
)]
pub async fn shrink(
    State(state): State<AppState>,
    Path(names): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    query: Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    run(state, Action::Shrink, names, (uri, headers, query), body).await
}

/// Checks the request, and makes the new index as a task.
///
/// # Errors
///
/// 400 for a bad parameter, body or name, or a target that exists; 404 for a missing source; the errors of
/// [`Request::create_body`] and [`fill`].
async fn run(
    state: AppState,
    action: Action,
    (source, target): (String, String),
    (uri, headers, Query(query)): (Uri, HeaderMap, Parameters),
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&axum::http::Method::POST, uri.path(), &source)?;
    let wait = tasks::api::waits(&query)?;
    // The longest a resize in the background may take is known only to one that runs there.
    let known = PARAMS
        .iter()
        .copied()
        .filter(|name| *name != "task_execution_timeout" || !wait);
    params::check(&uri, &query, &known.collect::<Vec<_>>())?;
    let pretty = render::is_pretty(&query)?;
    if params::boolean(&query, "copy_settings")? == Some(false) {
        let reason = "parameter [copy_settings] can not be explicitly set to [false]";
        return Err(OpenSearchError::illegal_argument(reason).into());
    }
    ActiveShards::parse(&query)?;
    params::time_value(&query, "task_execution_timeout")?;
    let request = Request::parse(action, &target, &body).map_err(OpenSearchError::from)?;
    let description = format!("{} from [{source}] to [{target}]", action.name());
    let engine = state.engine;
    let work: tasks::api::Work = Box::new(move |progress| {
        make(&engine, &request, (&source, &target), progress)?;
        let answer = json!({"acknowledged": true, "shards_acknowledged": true, "index": target});
        Ok((StatusCode::OK, answer))
    });
    let task = (ACTION, description);
    tasks::api::run(&state.tasks, (wait, &headers), task, pretty, work).await
}

/// Creates `target` as `request` says and fills it with the documents of `source`.
fn make(
    engine: &Engine,
    request: &Request,
    (source, target): (&str, &str),
    progress: &Progress,
) -> Result<(), IndexError> {
    let catalog = engine.catalog();
    let meta = catalog
        .get(source)
        .ok_or_else(|| IndexError::not_found(source))?;
    if meta.closed {
        return Err(IndexError::closed(&meta.name, &meta.uuid));
    }
    // A read block hides the documents from the copy too.
    catalog.resolve_for(source, edgewit_core::settings::Level::Read)?;
    catalog.check_new(target)?;
    let size = || Ok(engine.stats_of(source)?.bytes());
    let mut body = request.create_body(&meta, target, size)?;
    let held = last::take(&mut body);
    body["settings"][last::READ] = true.into();
    restore::create_as_is(engine, target, &body)?;
    let filled = copy(engine, source, target, progress)
        .and_then(|()| last::put(engine, target, &last::opened(held)));
    if let Err(error) = filled {
        // What is there is only a part. If it cannot be deleted either, its read block stays.
        if let Err(kept) = delete(engine, target) {
            tracing::warn!("[{target}], a part of [{source}], stays: {}", kept.reason);
        }
        return Err(error);
    }
    Ok(())
}

/// Copies every document of `source` into `target`: over the whole cluster on a node of one, here otherwise.
fn copy(
    engine: &Engine,
    source: &str,
    target: &str,
    progress: &Progress,
) -> Result<(), IndexError> {
    if let Some(peers) = engine.peers() {
        return peers.copy(source, target, progress);
    }
    // The copy reads what a search finds.
    engine.refresh(source)?;
    let every = reindex::Request {
        source: source.to_owned(),
        search: SearchRequest::default(),
        size: 1000,
        max_docs: None,
        proceed: true,
        dest: target.to_owned(),
        create: true,
        pipeline: None,
        routing: reindex::Routing::Keep,
        versions: IfVersion::default(),
        script: None,
        whole: true,
    };
    let mut write = |operations| -> Result<Vec<Applied>, IndexError> {
        crate::reindex::write(engine, None, operations, false, None)
    };
    let done = reindex::run(
        engine,
        engine.search_targets(source)?,
        &every,
        progress,
        &mut write,
    )?;
    if done.cancelled {
        return Err(cancelled());
    }
    if let Some(failure) = done.failures.first() {
        return Err(failed(&failure.id, &failure.reason));
    }
    engine.refresh(target).map(|_| ())
}

/// The error of a resize that a client cancelled.
pub(crate) fn cancelled() -> IndexError {
    IndexError::of(ErrorKind::TaskCancelledException, "The task is cancelled.")
}

/// The error of a resize that could not write document `id`.
pub(crate) fn failed(id: &str, reason: &str) -> IndexError {
    IndexError::of(
        ErrorKind::IoException,
        format!("copying document [{id}] failed: {reason}"),
    )
}

/// Deletes the index `target`: through the manager in a cluster, here otherwise.
///
/// # Errors
///
/// It cannot be deleted.
pub(crate) fn delete(engine: &Engine, target: &str) -> Result<(), IndexError> {
    match engine.peers() {
        Some(peers) => peers.delete_index(target),
        None => engine.delete_indices(target).map(|_| ()),
    }
}

/// The body of the `_reindex` that copies every document of `source` into `target`.
pub(crate) fn reindex_body(source: &str, target: &str) -> Value {
    json!({
        "conflicts": "proceed",
        "source": {"index": source},
        "dest": {"index": target, "op_type": "create"},
    })
}
