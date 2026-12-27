//! The tasks API in a cluster (ADR 0098). `GET /_tasks` and `POST /_tasks/_cancel` run on every live node and merge
//! their `nodes`, so a list shows the parts a background request runs on other nodes and `group_by=parents` puts them
//! under their parent. `GET` and `DELETE /_tasks/{id}`, `POST /_tasks/{id}/_cancel` and
//! `_rethrottle` run on the node the id names.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::{Query, Request},
    http::{Method, StatusCode, Uri, header, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use serde_json::Value;

use super::{
    background::{last, replaced},
    route::{Context, forward_for, run_here},
};
use crate::{cat::tasks, tasks::api::grouped};

/// How long a node may take to answer: `GET /_tasks/{id}` may wait for the task up to its own `timeout`.
const TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);

/// Handles a request of the tasks API.
pub(super) async fn run(context: &Arc<Context>, request: Request) -> Response {
    let path = request.uri().path().trim_matches('/').to_owned();
    let segments: Vec<&str> = path.split('/').collect();
    match (request.method().clone(), segments.as_slice()) {
        (Method::GET, ["_tasks"]) => everywhere(context, request, true).await,
        (Method::GET, ["_cat", "tasks"]) => table(context, request).await,
        (Method::POST, ["_tasks", "_cancel"]) => everywhere(context, request, false).await,
        (_, ["_tasks", id] | ["_tasks", id, "_cancel"] | [_, id, "_rethrottle"]) => {
            let node = id.split_once(':').map_or(*id, |(node, _)| node).to_owned();
            on_node(context, request, &node).await
        }
        _ => run_here(context, request).await,
    }
}

/// The request on the live node with id `node`; here when that is this node or no live node.
async fn on_node(context: &Arc<Context>, request: Request, node: &str) -> Response {
    let owner = context
        .cluster
        .state()
        .live_members()
        .find(|member| member.id == node && member.id != context.cluster.local.id)
        .cloned();
    match owner {
        Some(member) => forward_for(context, &member, request, TIMEOUT).await,
        None => run_here(context, request).await,
    }
}

/// The tasks of every live node, as the table `GET /_cat/tasks` answers.
async fn table(context: &Arc<Context>, request: Request) -> Response {
    let Ok(Query(query)) = Query::<Vec<(String, String)>>::try_from_uri(request.uri()) else {
        return run_here(context, request).await;
    };
    match tasks::checked(request.uri(), &query) {
        Ok(None) => {}
        Ok(Some(answer)) | Err(answer) => return answer,
    }
    let Ok(uri) = tasks::as_tasks(request.uri()).parse() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (mut parts, body) = request.into_parts();
    parts.uri = uri;
    let listed = everywhere(context, Request::from_parts(parts, body), true).await;
    if !listed.status().is_success() {
        return listed;
    }
    let by_node = by_node(listed).await.unwrap_or_default();
    tasks::answer(&query, &by_node).unwrap_or_else(|refused| refused)
}

/// The request on every live node, this one first, with their `nodes` merged; a list is then grouped as it asks.
async fn everywhere(context: &Arc<Context>, request: Request, list: bool) -> Response {
    let (mut parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let group = last(&parts.uri, "group_by").unwrap_or_else(|| "nodes".to_owned());
    let pretty = last(&parts.uri, "pretty").is_some_and(|value| value != "false");
    if list && !matches!(group.as_str(), "nodes" | "parents" | "none") {
        // This node refuses it as OpenSearch does.
        return run_here(context, rebuild(&parts, &body)).await;
    }
    parts.uri = local_named(&parts.uri, &context.cluster.local.id);
    if list && let Some(uri) = replaced(&parts.uri, "group_by", "nodes") {
        parts.uri = uri;
    }
    let here = run_here(context, rebuild(&parts, &body)).await;
    if !here.status().is_success() {
        return here;
    }
    let others: Vec<Member> = context
        .cluster
        .state()
        .live_members()
        .filter(|member| member.id != context.cluster.local.id)
        .cloned()
        .collect();
    let answers = futures_util::future::join_all(
        others
            .iter()
            .map(|member| forward_for(context, member, rebuild(&parts, &body), TIMEOUT)),
    )
    .await;
    let Some(mut merged) = by_node(here).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    for answer in answers {
        if !answer.status().is_success() {
            continue;
        }
        if let (Some(into), Some(Value::Object(nodes))) = (
            merged["nodes"].as_object_mut(),
            by_node(answer).await.map(|mut body| body["nodes"].take()),
        ) {
            into.extend(nodes);
        }
    }
    let body = if list {
        grouped(merged, &group)
    } else {
        merged
    };
    crate::render::json(&body, pretty)
}

/// The tasks by node a node answered.
async fn by_node(response: Response) -> Option<Value> {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// `uri` with `_local` in `nodes` naming this node, so the other nodes leave their own tasks out.
fn local_named(uri: &Uri, local: &str) -> Uri {
    match last(uri, "nodes") {
        Some(nodes) if nodes.split(',').any(|entry| entry.trim() == "_local") => {
            let named: Vec<&str> = nodes
                .split(',')
                .map(|entry| {
                    if entry.trim() == "_local" {
                        local
                    } else {
                        entry
                    }
                })
                .collect();
            replaced(uri, "nodes", &named.join(",")).unwrap_or_else(|| uri.clone())
        }
        _ => uri.clone(),
    }
}

fn rebuild(parts: &Parts, body: &Bytes) -> Request {
    let mut request = Request::new(Body::from(body.clone()));
    *request.method_mut() = parts.method.clone();
    *request.uri_mut() = parts.uri.clone();
    *request.headers_mut() = parts.headers.clone();
    *request.extensions_mut() = parts.extensions.clone();
    request.headers_mut().remove(header::CONTENT_LENGTH);
    request
}

#[cfg(test)]
mod tests;
