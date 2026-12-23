//! Sending the operations of a `_bulk` to the nodes with their shards.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{Method, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{ClusterState, Member};
use serde_json::{Map, Value, json};

use super::{Operation, nothing_written};
use crate::cluster::route::{Context, forward, run_here};

/// The operations of a `_bulk` that go to one node (`None`: this node, for those without a started shard): the
/// node, and the operations' positions in the request.
type Group = (Option<Member>, Vec<usize>);

/// The body with the lines of the operations at `positions`, which from now on are parts of it.
fn gather(operations: &mut [Operation], positions: &[usize]) -> Bytes {
    let size = positions
        .iter()
        .flat_map(|&position| &operations[position].lines)
        .map(|line| line.len() + 1)
        .sum();
    let mut body = Vec::with_capacity(size);
    let mut ends = Vec::with_capacity(positions.len());
    for &position in positions {
        for line in &operations[position].lines {
            body.extend_from_slice(line);
            // The lines of an operation sent before end with their newline.
            if !line.is_empty() && !line.ends_with(b"\n") {
                body.push(b'\n');
            }
        }
        ends.push(body.len());
    }
    let body = Bytes::from(body);
    let mut start = 0;
    for (&position, end) in positions.iter().zip(ends) {
        operations[position].lines = [body.slice(start..end), Bytes::new()];
        start = end;
    }
    body
}

/// Sends the operations at `positions` to their nodes in `state`, all nodes at once. Returns the longest `took` and
/// each operation's item, or the first response that failed as a whole.
pub(super) async fn send(
    context: &Arc<Context>,
    parts: &Parts,
    operations: &mut [Operation],
    positions: &[usize],
    state: &ClusterState,
) -> Result<(u64, Vec<(usize, Value)>), Response> {
    let mut groups: BTreeMap<Option<String>, Group> = BTreeMap::new();
    for &position in positions {
        let operation = &operations[position];
        let node = operation.node(state);
        let key = node.as_ref().map(|member| member.id.clone());
        let group = groups.entry(key).or_insert_with(|| (node, Vec::new()));
        group.1.push(position);
    }
    let query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let groups: Vec<_> = groups
        .into_values()
        .map(|(node, positions)| {
            let body = gather(operations, &positions);
            (node, positions, body)
        })
        .collect();
    let sends = groups.into_iter().map(|(node, positions, body)| {
        let mut request = Request::new(Body::from(body));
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
    let mut items = Vec::new();
    let mut took = 0;
    for (positions, response) in futures_util::future::join_all(sends).await {
        let status = response.status();
        if !status.is_success() && status != StatusCode::TOO_MANY_REQUESTS {
            return Err(response);
        }
        let (head, body) = response.into_parts();
        let Ok(bytes) = to_bytes(body, usize::MAX).await else {
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        };
        let Ok(Value::Object(answer)) = serde_json::from_slice::<Value>(&bytes) else {
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        };
        if status == StatusCode::TOO_MANY_REQUESTS {
            if !nothing_written(&answer) {
                return Err(Response::from_parts(head, Body::from(bytes)));
            }
            items.extend(positions.into_iter().map(|position| {
                let item = refusal(&operations[position], &answer);
                (position, item)
            }));
            continue;
        }
        took = took.max(answer.get("took").and_then(Value::as_u64).unwrap_or(0));
        let answered = answer
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        items.extend(positions.into_iter().zip(answered));
    }
    Ok((took, items))
}

/// The item of `operation`, whose node refused all it was sent with the error `answer`.
fn refusal(operation: &Operation, answer: &Map<String, Value>) -> Value {
    let action = operation.lines[0].split(|byte| *byte == b'\n').next();
    let action: Map<String, Value> = action
        .and_then(|line| serde_json::from_slice(line).ok())
        .unwrap_or_default();
    let error = answer.get("error").unwrap_or(&Value::Null);
    action
        .into_iter()
        .map(|(kind, meta)| {
            let item = json!({
                "_index": meta["_index"],
                "_id": meta["_id"],
                "status": StatusCode::TOO_MANY_REQUESTS.as_u16(),
                "error": {"type": error["type"], "reason": error["reason"]},
            });
            (kind, item)
        })
        .collect()
}
