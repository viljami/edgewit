//! `GET /_cluster/pending_tasks` (ADR 0061): the metadata changes and commands waiting in the cluster manager's task
//! queue ([`crate::cluster::tasks`]). In a cluster the manager answers; a node outside a cluster applies each change
//! as it comes, so it has none.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/pending-tasks/>

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use serde_json::{Value, json};

use crate::{
    cat::node_info::duration_text,
    cluster::{Cluster, tasks::Pending},
    params, render,
};

/// The parameters this route accepts.
pub const ALLOWED: &[&str] = &["local", "cluster_manager_timeout", "master_timeout"];

/// The tasks the cluster manager has not finished, as this node knows them.
#[must_use]
pub fn pending(cluster: Option<&Arc<Cluster>>) -> Vec<Pending> {
    cluster
        .map(|cluster| cluster.tasks.pending())
        .unwrap_or_default()
}

/// Handles `GET /_cluster/pending_tasks`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a bad value.
#[utoipa::path(
    get,
    path = "/_cluster/pending_tasks",
    responses((status = 200, description = "The pending tasks.", content_type = "application/json"))
)]
pub async fn pending_tasks(
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    params::boolean(&query, "local")?;
    params::time_value(&query, "cluster_manager_timeout")?;
    params::time_value(&query, "master_timeout")?;
    let pretty = render::is_pretty(&query)?;
    Ok(render::json(&body(&pending(cluster.as_ref())), pretty))
}

/// The answer: OpenSearch's `PendingClusterTasksResponse`.
#[must_use]
pub fn body(tasks: &[Pending]) -> Value {
    let tasks: Vec<Value> = tasks
        .iter()
        .map(|task| {
            let millis = u64::try_from(task.time_in_queue.as_millis()).unwrap_or(u64::MAX);
            json!({
                "insert_order": task.insert_order,
                "priority": task.priority.as_str(),
                "source": task.source,
                "executing": task.executing,
                "time_in_queue_millis": millis,
                "time_in_queue": duration_text(millis),
            })
        })
        .collect();
    json!({ "tasks": tasks })
}

#[cfg(test)]
mod tests;
