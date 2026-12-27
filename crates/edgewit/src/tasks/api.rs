//! `GET /_tasks`, `GET /_tasks/{task_id}`, `POST /_tasks/_cancel`, `POST /_tasks/{task_id}/_cancel` (ADR 0041) and
//! `DELETE /_tasks/{task_id}` (ADR 0396),
//! and [`run`], which runs a long request as a task.
//! <https://docs.opensearch.org/3.10/api-reference/tasks/>

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    progress::Progress,
    units,
};
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

use super::{Deletion, Detail, Outcome, Tasks};
use crate::{error::OpenSearchError, node::Node, params, render, state::AppState};

/// The action of the listing task `GET /_tasks` shows of itself.
const LIST_ACTION: &str = "cluster:monitor/tasks/lists";

/// How long `wait_for_completion=true` waits without a `timeout`: OpenSearch's default.
const DEFAULT_WAIT: Duration = Duration::from_secs(30);

const LIST_PARAMS: &[&str] = &[
    "actions",
    "detailed",
    "nodes",
    "parent_task_id",
    "group_by",
    "wait_for_completion",
    "timeout",
];
const GET_PARAMS: &[&str] = &["wait_for_completion", "timeout"];
const CANCEL_PARAMS: &[&str] = &["actions", "nodes", "parent_task_id", "wait_for_completion"];

/// The work of a task: given its progress, the status and body of its answer.
pub type Work = Box<dyn FnOnce(&Progress) -> Result<(StatusCode, Value), IndexError> + Send>;

/// Runs `work` on a blocking thread as a task for `action`, described by `description`, a part of the task the
/// [`super::PARENT`] header names, if any. With `wait`, answers what the work answers and forgets the task; without,
/// answers `{"task": "<node>:<id>"}` at once and keeps the result for `GET /_tasks/{id}`. The task ends when the work
/// does, even if the client has gone.
///
/// # Errors
///
/// With `wait`, the work's error.
pub async fn run(
    tasks: &Arc<Tasks>,
    (wait, headers): (bool, &HeaderMap),
    (action, description): (&'static str, String),
    pretty: bool,
    work: Work,
) -> Result<Response, Response> {
    let parent = headers
        .get(super::PARENT)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let started = tasks.start_under(action, description, true, parent);
    let id = started.id;
    let progress = started.progress.unwrap_or_default();
    let handle =
        tokio::task::spawn_blocking(crate::security::audit::carried(move || work(&progress)));
    let (send, receive) = oneshot::channel();
    let owner = Arc::clone(tasks);
    tokio::spawn(async move {
        let result = handle.await.unwrap_or_else(|_| {
            Err(IndexError::of(
                ErrorKind::IllegalStateException,
                "the task stopped unexpectedly",
            ))
        });
        if wait {
            owner.finish(id, None);
            let _ = send.send(result);
        } else {
            owner.finish(id, Some(outcome(result)));
        }
    });
    if !wait {
        let body = json!({"task": format!("{}:{id}", tasks.node())});
        return Ok(render::json(&body, pretty));
    }
    let result = receive.await.unwrap_or_else(|_| {
        Err(IndexError::of(
            ErrorKind::IllegalStateException,
            "the task stopped unexpectedly",
        ))
    });
    let (status, body) = result.map_err(OpenSearchError::from)?;
    Ok((status, render::json(&body, pretty)).into_response())
}

/// What a finished task keeps: its response, with every counter and the human-readable throttle times OpenSearch
/// stores, or its error.
fn outcome(result: Result<(StatusCode, Value), IndexError>) -> Outcome {
    match result {
        Ok((_, body)) => Ok(kept(body)),
        Err(err) => Err(OpenSearchError::from(err).body()["error"].take()),
    }
}

/// A finished task's response as it is kept: with every counter and the human-readable throttle times.
#[must_use]
pub fn kept(mut body: Value) -> Value {
    if let Some(object) = body.as_object_mut()
        && object.contains_key("throttled_millis")
    {
        for counter in ["updated", "created", "deleted"] {
            object.entry(counter).or_insert(0.into());
        }
        for (name, of) in [
            ("throttled", "throttled_millis"),
            ("throttled_until", "throttled_until_millis"),
        ] {
            let text = match object[of].as_i64() {
                None | Some(0) => "0s".to_owned(),
                Some(millis) => units::time_text(millis),
            };
            object.insert(name.into(), text.into());
        }
    }
    body
}

/// Whether `wait_for_completion` asks to wait: `true` unless it is `false`.
///
/// # Errors
///
/// A 400 for a value that is not a boolean.
pub fn waits(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
    Ok(params::boolean(query, "wait_for_completion")?.unwrap_or(true))
}

/// Handles `GET /_tasks`: the running tasks of this node, filtered by `actions`, `nodes` and `parent_task_id`.
///
/// # Errors
///
/// A 400 for an unknown parameter or `group_by` value.
#[utoipa::path(
    get,
    path = "/_tasks",
    responses((status = 200, description = "The running tasks, by node (`group_by=nodes`), by parent or as a list."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, LIST_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let group = group_by(&query)?;
    let body = grouped(listed(&state, &query)?, group);
    Ok(render::json(&body, pretty))
}

/// The `group_by` of `query`.
pub(super) fn group_by(query: &[(String, String)]) -> Result<&str, OpenSearchError> {
    let group = params::last(query, "group_by").unwrap_or("nodes");
    if matches!(group, "nodes" | "parents" | "none") {
        return Ok(group);
    }
    Err(OpenSearchError::illegal_argument(format!(
        "[group_by] must be one of [nodes], [parents] or [none] but was [{group}]"
    )))
}

/// The tasks of this node that `query` selects, by node, the one that lists them included.
///
/// # Errors
///
/// A 400 for an invalid value.
pub fn listed(state: &AppState, query: &[(String, String)]) -> Result<Value, OpenSearchError> {
    params::boolean(query, "wait_for_completion")?;
    params::time_value(query, "timeout")?;
    let detail = if params::boolean(query, "detailed")?.unwrap_or(false) {
        Detail::Detailed
    } else {
        Detail::Brief
    };
    if let Some(parent) = params::last(query, "parent_task_id").filter(|id| !id.is_empty()) {
        parse(parent)?;
    }
    let tasks = &state.tasks;
    let listing = tasks.start(LIST_ACTION, String::new(), false);
    let wanted = filter(query, &state.node);
    let running = tasks.running(&wanted, detail);
    tasks.finish(listing.id, None);
    Ok(by_node(&state.node, tasks, running))
}

/// `GET /_tasks`'s answer from the tasks by node, `{"nodes": {<id>: {…, "tasks": {…}}}}`, as `group_by` asks:
/// unchanged for `nodes`; for `parents`, every task under `tasks` by id, each with its `children` that run on any
/// node; for `none`, a list.
#[must_use]
pub fn grouped(by_node: Value, group: &str) -> Value {
    if group == "nodes" {
        return by_node;
    }
    let mut all: Map<String, Value> = Map::new();
    if let Some(nodes) = by_node["nodes"].as_object() {
        for node in nodes.values() {
            if let Some(tasks) = node["tasks"].as_object() {
                all.extend(tasks.clone());
            }
        }
    }
    if group != "parents" {
        return json!({"tasks": all.into_values().collect::<Vec<_>>()});
    }
    let mut children: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut tops = Map::new();
    for (id, task) in all.clone() {
        match task["parent_task_id"].as_str() {
            Some(parent) if all.contains_key(parent) => {
                children.entry(parent.to_owned()).or_default().push(task);
            }
            _ => {
                tops.insert(id, task);
            }
        }
    }
    for (id, task) in &mut tops {
        if let Some(children) = children.remove(id) {
            task["children"] = children.into();
        }
    }
    json!({"tasks": tops})
}

/// Handles `GET /_tasks/{task_id}`: the task, `completed`, and its `response` or `error` once done. With
/// `wait_for_completion=true` it waits for the end, up to `timeout` (30 s by default).
///
/// # Errors
///
/// A 400 for a malformed id, a 404 for a task this node neither runs nor keeps, a 504 when the wait runs out.
#[utoipa::path(
    get,
    path = "/_tasks/{task_id}",
    params(("task_id" = String, Path, description = "`<node id>:<number>`, as the request that started it answered.")),
    responses((status = 200, description = "`completed`, `task`, and `response` or `error` once done."))
)]
pub async fn get(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, GET_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let wait = params::boolean(&query, "wait_for_completion")?.unwrap_or(false);
    params::time_value(&query, "timeout")?;
    let timeout = params::last(&query, "timeout")
        .and_then(params::duration)
        .unwrap_or(DEFAULT_WAIT);
    let id = known(&state.tasks, &task_id)?;
    if wait && let Some(mut done) = state.tasks.watch(id) {
        let waited = tokio::time::timeout(timeout, done.wait_for(|done| *done)).await;
        if waited.is_err() {
            return Err(OpenSearchError::timeout(format!(
                "Timed out waiting for completion of [{task_id}]"
            ))
            .into());
        }
    }
    let body = state
        .tasks
        .get(id)
        .ok_or_else(|| missing(&task_id))
        .map_err(OpenSearchError::from)?;
    Ok(render::json(&body, pretty))
}

/// Handles `POST /_tasks/_cancel`: asks every running task `actions` and `nodes` select to stop.
///
/// # Errors
///
/// A 400 for an unknown parameter.
#[utoipa::path(
    post,
    path = "/_tasks/_cancel",
    responses((status = 200, description = "The tasks asked to stop, by node."))
)]
pub async fn cancel_all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, CANCEL_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    params::boolean(&query, "wait_for_completion")?;
    let cancelled = state.tasks.cancel(None, filter(&query, &state.node));
    Ok(render::json(
        &by_node(&state.node, &state.tasks, cancelled),
        pretty,
    ))
}

/// Handles `POST /_tasks/{task_id}/_cancel`: asks the task to stop before its next batch. Its answer then says
/// `"canceled": "by user request"`.
///
/// # Errors
///
/// A 400 for a malformed id or an unknown parameter.
#[utoipa::path(
    post,
    path = "/_tasks/{task_id}/_cancel",
    params(("task_id" = String, Path, description = "`<node id>:<number>`.")),
    responses((status = 200, description = "The task, by node; `node_failures` when it is not running."))
)]
pub async fn cancel(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, CANCEL_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    params::boolean(&query, "wait_for_completion")?;
    let (node, number) = parse(&task_id)?;
    let cancelled = match number {
        Some(id) if node == state.tasks.node() => {
            state.tasks.cancel(Some(id), filter(&query, &state.node))
        }
        _ => BTreeMap::new(),
    };
    let mut body = by_node(&state.node, &state.tasks, cancelled.clone());
    if cancelled.is_empty() {
        body["node_failures"] = failed_node(
            &state.tasks,
            node,
            &format!("task [{task_id}] is not found"),
        );
    }
    Ok(render::json(&body, pretty))
}

/// `node_failures` of a request for a task of `node`: `missing` says that this node does not run it.
pub(super) fn failed_node(tasks: &Tasks, node: &str, missing: &str) -> Value {
    let cause = if node == tasks.node() {
        json!({"type": "resource_not_found_exception", "reason": missing})
    } else {
        let reason = format!("No such node [{node}]");
        json!({"type": "no_such_node_exception", "reason": reason, "node_id": node})
    };
    json!([{
        "type": "failed_node_exception",
        "reason": format!("Failed node [{node}]"),
        "node_id": node,
        "caused_by": cause,
    }])
}

/// Handles `DELETE /_tasks/{task_id}`: forgets the result of a task that is done.
///
/// # Errors
///
/// A 400 for a malformed id or an unknown parameter, a 404 for a task this node does not keep, a 409 for one that runs.
#[utoipa::path(
    delete,
    path = "/_tasks/{task_id}",
    params(("task_id" = String, Path, description = "`<node id>:<number>`.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let id = known(&state.tasks, &task_id)?;
    match state.tasks.delete(id) {
        Deletion::Deleted => Ok(render::json(&json!({"acknowledged": true}), pretty)),
        Deletion::Missing => Err(OpenSearchError::from(missing(&task_id)).into()),
        Deletion::Running => Err(OpenSearchError::from(IndexError::of(
            ErrorKind::RemoteStatusException(409),
            format!(
                "task [{task_id}] is still running and cannot be deleted; use the cancel tasks API to cancel running \
                 tasks"
            ),
        ))
        .into()),
    }
}

/// The task number of `task_id` when this node knows it.
fn known(tasks: &Tasks, task_id: &str) -> Result<u64, OpenSearchError> {
    let (node, number) = parse(task_id)?;
    if node != tasks.node() {
        return Err(IndexError::of(
            ErrorKind::ResourceNotFoundException,
            format!(
                "task [{task_id}] belongs to the node [{node}] which isn't part of the cluster and there is no record \
                 of the task"
            ),
        )
        .with_caused_by(missing(task_id))
        .into());
    }
    match number {
        Some(id) if tasks.contains(id) => Ok(id),
        _ => Err(missing(task_id).into()),
    }
}

fn missing(task_id: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceNotFoundException,
        format!("task [{task_id}] isn't running and hasn't stored its results"),
    )
}

/// The node and number of a task id, `<node>:<number>`; a negative number is `None`.
pub(super) fn parse(task_id: &str) -> Result<(&str, Option<u64>), OpenSearchError> {
    let malformed = || IndexError::illegal_argument(format!("malformed task id {task_id}"));
    let parts = task_id.split_once(':');
    let (node, number) = parts
        .filter(|(node, _)| !node.is_empty())
        .ok_or_else(malformed)?;
    let id: i64 = number
        .parse()
        .map_err(|_| malformed().with_caused_by(IndexError::number_format(number)))?;
    Ok((node, u64::try_from(id).ok()))
}

/// Whether a task with an action and a parent passes the `actions`, `nodes` and `parent_task_id` parameters;
/// an empty `parent_task_id` selects any.
fn filter(query: &[(String, String)], node: &Node) -> impl Fn(&str, Option<&str>) -> bool + use<> {
    let actions: Vec<String> = params::last(query, "actions")
        .map(|list| list.split(',').map(str::trim).map(str::to_owned).collect())
        .unwrap_or_default();
    let here = params::last(query, "nodes").is_none_or(|list| {
        list.split(',').map(str::trim).any(|entry| {
            matches!(entry, "_all" | "_local" | "*") || entry == node.id || entry == node.name
        })
    });
    let parent = params::last(query, "parent_task_id")
        .filter(|parent| !parent.is_empty())
        .map(str::to_owned);
    move |action, of| {
        here && parent.as_deref().is_none_or(|parent| of == Some(parent))
            && (actions.is_empty() || actions.iter().any(|pattern| glob_matches(pattern, action)))
    }
}

/// Tasks keyed `<node>:<id>`.
fn keyed(tasks: &Tasks, entries: BTreeMap<u64, Value>) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(id, task)| (format!("{}:{id}", tasks.node()), task))
        .collect()
}

/// `{"nodes": {<id>: {<node>, "tasks": {…}}}}`, with no node when there is no task.
pub(super) fn by_node(node: &Node, tasks: &Tasks, entries: BTreeMap<u64, Value>) -> Value {
    if entries.is_empty() {
        return json!({"nodes": {}});
    }
    let address = node.publish_address();
    json!({"nodes": {node.id.as_str(): {
        "name": node.name,
        "transport_address": address.to_string(),
        "host": address.ip().to_string(),
        "ip": address.to_string(),
        "roles": node.sorted_roles(),
        "attributes": node.attributes,
        "tasks": keyed(tasks, entries),
    }}})
}
