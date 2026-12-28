//! `GET /_insights/live_queries` (ADR 0413): the searches that run now, on all nodes, with what they used so far.
//! <https://docs.opensearch.org/3.10/observing-your-data/query-insights/live-queries/>

use std::{cmp::Reverse, collections::BTreeMap};

use axum::{
    Extension,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use serde_json::{Value, json};

use super::{
    between::{self, Look},
    record::Metric,
    viewer::Viewer,
};
use crate::{
    error::OpenSearchError,
    params, render,
    security::Caller,
    state::AppState,
    tasks::search::{Listed, WHOLE},
};

const PARAMS: &[&str] = &[
    "nodeId",
    "verbose",
    "use_finished_cache",
    "sort",
    "wlmGroupId",
    "size",
];

/// How many searches are shown when the request does not say.
const SIZE: i32 = 100;

/// Which searches are asked for.
#[derive(Debug, PartialEq, Eq)]
struct Wanted {
    metric: Metric,
    size: usize,
    is_whole: bool,
    with_finished: bool,
}

impl Wanted {
    /// Reads the parameters `query` of a request to `path`.
    fn read(path: &str, query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let refused = |reason: String| {
            OpenSearchError::illegal_argument(format!("request [{path}] contains invalid {reason}"))
        };
        let is_whole = params::boolean(query, "verbose")?.unwrap_or(true);
        let with_finished = params::boolean(query, "use_finished_cache")?.unwrap_or(false);
        let name = params::last(query, "sort").unwrap_or("latency");
        let metric =
            Metric::named(name).ok_or_else(|| refused(format!("sort metric type [{name}]")))?;
        let size = params::int(query, "size")?.unwrap_or(SIZE);
        let positive = usize::try_from(size).ok().filter(|size| *size > 0);
        let size = positive
            .ok_or_else(|| refused(format!("size parameter [{size}]. size must be positive")))?;
        Ok(Self {
            metric,
            size,
            is_whole,
            with_finished,
        })
    }
}

/// Handles `GET /_insights/live_queries`: the searches that run now, those first that take longest or used most.
///
/// # Errors
///
/// 400 for a parameter that cannot be.
#[utoipa::path(
    get,
    path = "/_insights/live_queries",
    params(
        ("nodeId" = Option<String>, Query, description = "Node ids, names or filters, comma-separated."),
        ("verbose" = Option<bool>, Query, description = "`false` leaves out what each searches for and what it used."),
        ("sort" = Option<String>, Query, description = "`latency` (the default), `cpu` or `memory`: the highest first."),
        ("size" = Option<i32>, Query, description = "At most so many searches; 100 by default."),
        ("wlmGroupId" = Option<String>, Query, description = "Only searches of this workload group."),
        ("use_finished_cache" = Option<bool>, Query, description = "`true` adds `finished_queries`: those that ended since they were asked for first.")
    ),
    responses(
        (status = 200, description = "`live_queries`, and `finished_queries` if they are asked for."),
        (status = 400, description = "A parameter that cannot be.")
    )
)]
pub async fn queries(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let wanted = Wanted::read(uri.path(), &query)?;
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let look = Look {
        is_whole: wanted.is_whole,
        with_finished: wanted.with_finished,
    };
    let nodes = params::last(&query, "nodeId").filter(|list| !list.is_empty());
    let seen = between::look(&state, nodes, look).await;
    let (mut running, mut finished) = (Vec::new(), Vec::new());
    for node in seen {
        running.extend(node.running);
        finished.extend(node.finished);
    }
    let viewer = Viewer::new(&state.node.settings, caller.as_deref());
    finished.retain(|record| viewer.sees(Some(record.who())));
    let group = params::last(&query, "wlmGroupId");
    let mut answer = json!({"live_queries": live(running, &viewer, &wanted, group)});
    if wanted.with_finished {
        finished.sort_by_key(|record| Reverse(record.cost.of(wanted.metric)));
        let shown = finished.iter().take(wanted.size);
        answer["finished_queries"] = shown.map(|record| record.finished()).collect();
    }
    Ok(render::json(&answer, pretty))
}

/// The whole searches among `running` that `viewer` sees, each with its parts.
fn live(running: Vec<Listed>, viewer: &Viewer, wanted: &Wanted, group: Option<&str>) -> Vec<Value> {
    let (mut wholes, mut inner) = (Vec::new(), BTreeMap::<String, Vec<Listed>>::new());
    let ids: Vec<String> = running.iter().map(|task| task.id.clone()).collect();
    for task in running {
        match &task.parent {
            Some(parent) if ids.contains(parent) => {
                inner.entry(parent.clone()).or_default().push(task);
            }
            _ if task.task["action"] == WHOLE => wholes.push(task),
            // Its search has ended, or runs on a node that does not answer.
            _ => {}
        }
    }
    let mut shown: Vec<(u64, Value)> = wholes
        .into_iter()
        .filter(|whole| {
            let of = whole.who.as_ref().map(|who| who.group.as_str());
            viewer.sees(whole.who.as_ref()) && group.is_none_or(|group| of == Some(group))
        })
        .map(|whole| {
            let mut parts = Vec::new();
            below(&whole.id, &mut inner, &mut parts);
            let search = record(&whole, &parts);
            let key = match wanted.metric {
                Metric::Latency => "total_latency_millis",
                Metric::Cpu => "total_cpu_nanos",
                Metric::Memory => "total_memory_bytes",
            };
            (search[key].as_u64().unwrap_or_default(), search)
        })
        .collect();
    shown.sort_by_key(|(value, _)| Reverse(*value));
    shown.truncate(wanted.size);
    shown.into_iter().map(|(_, search)| search).collect()
}

/// Moves the tasks below `id` from `inner` to `parts`, each before those below it.
fn below(id: &str, inner: &mut BTreeMap<String, Vec<Listed>>, parts: &mut Vec<Listed>) {
    for task in inner.remove(id).unwrap_or_default() {
        let id = task.id.clone();
        parts.push(task);
        below(&id, inner, parts);
    }
}

fn status(task: &Value) -> &'static str {
    if task["cancelled"] == true {
        "cancelled"
    } else {
        "running"
    }
}

/// The search `whole` with its `parts`.
fn record(whole: &Listed, parts: &[Listed]) -> Value {
    let nanos = whole.task["running_time_in_nanos"]
        .as_u64()
        .unwrap_or_default();
    let mut shown = json!({
        "id": whole.id,
        "status": status(&whole.task),
        "start_time": whole.task["start_time_in_millis"],
        "total_latency_millis": nanos / 1_000_000,
        "total_cpu_nanos": whole.nanos + parts.iter().map(|part| part.nanos).sum::<u64>(),
        "total_memory_bytes": whole.bytes + parts.iter().map(|part| part.bytes).sum::<u64>(),
        "coordinator_task": task(whole),
        "shard_tasks": parts.iter().map(task).collect::<Vec<_>>(),
    });
    if let Some(who) = &whole.who {
        shown["wlm_group_id"] = json!(who.group);
        who.show_user(&mut shown);
    }
    shown
}

fn task(of: &Listed) -> Value {
    let mut shown = json!({
        "task_id": of.id,
        "node_id": of.node,
        "action": of.task["action"],
        "status": status(&of.task),
        "start_time": of.task["start_time_in_millis"],
        "running_time_nanos": of.task["running_time_in_nanos"],
        "cpu_nanos": of.nanos,
        "memory_bytes": of.bytes,
    });
    if let Some(description) = of.task.get("description") {
        shown["description"] = description.clone();
    }
    shown
}

#[cfg(test)]
mod tests;
