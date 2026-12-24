//! `GET /_cat/tasks`: what `GET /_tasks` lists, one task on a row.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-tasks/>

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use serde_json::Value;

use super::{
    columns::{TASKS, TASKS_DETAILED},
    table::{Cell, Table},
    time_of_day,
};
use crate::{info::OPENSEARCH_VERSION, params, state::AppState, tasks::api};

/// The parameters besides those of every `_cat` API; `GET /_tasks` takes them too.
const ACCEPT: [&str; 6] = [
    "actions",
    "detailed",
    "nodes",
    "parent_task_id",
    "timeout",
    "wait_for_completion",
];

/// Handles `GET /_cat/tasks`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column, or an invalid value.
#[utoipa::path(
    get,
    path = "/_cat/tasks",
    responses((status = 200, description = "The running tasks, one row each."))
)]
pub async fn tasks(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if let Some(help) = checked(&uri, &query)? {
        return Ok(help);
    }
    let by_node = api::listed(&state, &query)?;
    answer(&query, &by_node)
}

/// Refuses parameters the API does not take, and answers a request for `help`.
pub(crate) fn checked(uri: &Uri, query: &[(String, String)]) -> Result<Option<Response>, Response> {
    table(query)?.check(uri, query, &ACCEPT)
}

/// The URI of the `GET /_tasks` that lists the same tasks as the `GET /_cat/tasks` at `uri`.
pub(crate) fn as_tasks(uri: &Uri) -> String {
    let parameters = uri.query().unwrap_or_default().split('&');
    let kept: Vec<&str> = parameters
        .filter(|part| ACCEPT.contains(&part.split('=').next().unwrap_or_default()))
        .collect();
    format!("/_tasks?{}", kept.join("&"))
}

fn table(query: &[(String, String)]) -> Result<&'static Table, Response> {
    let detailed = params::boolean(query, "detailed")?.unwrap_or(false);
    Ok(if detailed { &TASKS_DETAILED } else { &TASKS })
}

/// The table of the tasks `GET /_tasks` answers by node.
pub(crate) fn answer(query: &[(String, String)], by_node: &Value) -> Result<Response, Response> {
    let nodes = by_node["nodes"].as_object().into_iter().flatten();
    let mut rows: Vec<(&Value, &Value)> = nodes
        .flat_map(|(_, node)| {
            let tasks = node["tasks"].as_object().into_iter().flatten();
            tasks.map(move |(_, task)| (node, task))
        })
        .collect();
    rows.sort_by_key(|(_, task)| (task["node"].as_str(), task["id"].as_u64()));
    table(query)?.answer(query, &rows, |(node, task), column| {
        cell(node, task, column)
    })
}

fn cell(node: &Value, task: &Value, column: &str) -> Option<Cell> {
    let text = |value: &Value| Some(value.as_str()?.into());
    let address = |port: bool| {
        let (ip, at) = node["ip"].as_str()?.rsplit_once(':')?;
        Some(if port { at } else { ip }.into())
    };
    let started = task["start_time_in_millis"].as_u64()?;
    match column {
        "id" => task["id"].as_u64().map(Cell::Number),
        "node_id" => {
            let id = task["node"].as_str()?;
            Some(id.chars().take(4).collect::<String>().into())
        }
        "action" | "type" | "description" => text(&task[column]),
        "task_id" => Some(format!("{}:{}", task["node"].as_str()?, task["id"]).into()),
        "parent_task_id" => Some(task[column].as_str().unwrap_or("-").into()),
        "start_time" => Some(Cell::Number(started)),
        "timestamp" => Some(time_of_day(started / 1000).into()),
        "running_time_ns" => task["running_time_in_nanos"].as_u64().map(Cell::Number),
        "running_time" => task["running_time_in_nanos"].as_u64().map(Cell::Nanos),
        "ip" => address(false),
        "port" => address(true),
        "node" => text(&node["name"]),
        "version" => Some(OPENSEARCH_VERSION.into()),
        "x_opaque_id" => Some(
            task["headers"]["X-Opaque-Id"]
                .as_str()
                .unwrap_or("-")
                .into(),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
