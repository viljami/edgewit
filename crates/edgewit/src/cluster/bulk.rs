//! `_bulk` in a cluster (ADR 0022): the coordinating node reads the operations, gives each one without an `_id` a
//! generated id, and sends each node the operations on its shards as one `_bulk`, all nodes at once. The items come
//! back in the request's order. A body that does not parse runs here, so its error is the single node's.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::ShardState};
use serde_json::{Map, Value, json};

use super::route::{Context, forward, percent_decode, run_here};

/// The operations of a `_bulk` that go to one node (`None`: this node, for those without a started shard): the
/// node, the operations' positions in the request, and their lines.
type Group = (Option<Member>, Vec<usize>, Vec<u8>);

/// One operation: its lines, as they go on to its node.
struct Operation {
    lines: Vec<u8>,
    /// The node that runs it; `None` runs it here.
    node: Option<Member>,
}

/// Runs a `_bulk` request over the nodes.
pub async fn run(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let default_index = parts
        .uri
        .path()
        .trim_start_matches('/')
        .split_once('/')
        .map(|(index, _)| percent_decode(index));
    let Some(operations) =
        split(context, &body, default_index.as_deref()).filter(|ops| !ops.is_empty())
    else {
        return run_here(context, Request::from_parts(parts, Body::from(body))).await;
    };
    let mut groups: BTreeMap<Option<String>, Group> = BTreeMap::new();
    for (position, operation) in operations.into_iter().enumerate() {
        let key = operation.node.as_ref().map(|member| member.id.clone());
        let group = groups
            .entry(key)
            .or_insert_with(|| (operation.node.clone(), Vec::new(), Vec::new()));
        group.1.push(position);
        group.2.extend_from_slice(&operation.lines);
    }
    let query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let sends = groups.into_values().map(|(node, positions, lines)| {
        let mut request = Request::new(Body::from(lines));
        *request.method_mut() = Method::POST;
        *request.uri_mut() = format!("/_bulk{query}").parse().unwrap_or_default();
        *request.headers_mut() = parts.headers.clone();
        async move {
            let response = match &node {
                Some(member) if member.id != context.cluster.local.id => {
                    forward(context, member, request).await
                }
                _ => run_here(context, request).await,
            };
            (positions, response)
        }
    });
    let mut items: Vec<(usize, Value)> = Vec::new();
    let (mut took, mut errors) = (0, false);
    for (positions, response) in futures_util::future::join_all(sends).await {
        if !response.status().is_success() {
            return response;
        }
        let Ok(bytes) = to_bytes(response.into_body(), usize::MAX).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let Ok(Value::Object(answer)) = serde_json::from_slice::<Value>(&bytes) else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        took = took.max(answer.get("took").and_then(Value::as_u64).unwrap_or(0));
        errors |= answer
            .get("errors")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let answered = answer
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        items.extend(positions.into_iter().zip(answered));
    }
    items.sort_by_key(|(position, _)| *position);
    let body = json!({
        "took": took,
        "errors": errors,
        "items": items.into_iter().map(|(_, item)| item).collect::<Vec<_>>(),
    });
    let mut response = Response::new(Body::from(body.to_string()));
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json; charset=UTF-8"),
    );
    response
}

/// The operations of `body` with their nodes, or `None` when the body does not parse as `_bulk`.
fn split(context: &Context, body: &[u8], default_index: Option<&str>) -> Option<Vec<Operation>> {
    let mut lines = body
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace));
    let state = context.cluster.state();
    let catalog = context.engine.catalog();
    let mut operations = Vec::new();
    while let Some(line) = lines.next() {
        let Ok(Value::Object(mut action)) = serde_json::from_slice::<Value>(line) else {
            return None;
        };
        if action.len() != 1 {
            return None;
        }
        let (kind, meta) = action.iter_mut().next()?;
        let kind = kind.clone();
        let meta: &mut Map<String, Value> = meta.as_object_mut()?;
        let source = match kind.as_str() {
            "index" | "create" | "update" => Some(lines.next()?),
            "delete" => None,
            _ => return None,
        };
        let index = match meta.get("_index") {
            Some(Value::String(index)) => index.clone(),
            None => default_index?.to_owned(),
            Some(_) => return None,
        };
        meta.insert("_index".to_owned(), Value::String(index.clone()));
        let id = match meta.get("_id") {
            Some(Value::String(id)) => Some(id.clone()),
            None if kind != "delete" && kind != "update" => {
                let id = edgewit_core::id::generate().ok()?;
                meta.insert("_id".to_owned(), Value::String(id.clone()));
                Some(id)
            }
            _ => None,
        };
        let node = id.and_then(|id| {
            let meta = catalog.get(&catalog.write_index(&index).ok()?)?;
            let number = edgewit_core::routing::shard_of(&id, meta.settings.number_of_shards);
            match state.shard(&meta.uuid, number) {
                ShardState::Started(member) => Some(member.clone()),
                ShardState::Unassigned | ShardState::Initializing(_) => None,
            }
        });
        let mut lines_out = serde_json::to_vec(&action).ok()?;
        lines_out.push(b'\n');
        if let Some(source) = source {
            lines_out.extend_from_slice(source);
            lines_out.push(b'\n');
        }
        operations.push(Operation {
            lines: lines_out,
            node,
        });
    }
    Some(operations)
}
