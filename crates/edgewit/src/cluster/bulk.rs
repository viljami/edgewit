//! `_bulk` in a cluster (ADR 0022): the coordinating node reads the operations, gives each one without an `_id` a
//! generated id, and sends each node the operations on its shards as one `_bulk`, all nodes at once. The items come
//! back in the request's order. A body that does not parse runs here, so its error is the single node's.
//!
//! An operation whose node no longer holds its primary (the primary moved, or this node routed with an older cluster
//! state) is sent again once a newer state arrives, for up to [`RETRY_FOR`], as OpenSearch retries a write on its
//! primary's new node. A node that is working on as many bytes of writes as it takes refuses its operations: a client
//! gets a 429 for each of them, and Edgewit's own writes, which no client sends again, are sent again here (ADR 0131).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{ClusterState, Member, state::ShardState};
use edgewit_core::engine::Engine;
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use super::route::{Context, forward, metadata, percent_decode, routing, run_here, unavailable};
use crate::{auto_create::wanted, pressure::FromClient};

/// How long operations whose primary moved are sent again: OpenSearch's default bulk `timeout`.
const RETRY_FOR: Duration = Duration::from_secs(60);

/// How long to wait for a newer cluster state before sending such operations again anyway.
const RETRY_PAUSE: Duration = Duration::from_secs(1);

/// How long an index another node created may take to reach this node, and how often to look.
const ARRIVAL: Duration = Duration::from_secs(30);
const ARRIVAL_PAUSE: Duration = Duration::from_millis(20);

/// The operations of a `_bulk` that go to one node (`None`: this node, for those without a started shard): the
/// node, and the operations' positions in the request.
type Group = (Option<Member>, Vec<usize>);

/// One operation. A bulk is held until every node has answered, so its lines share memory: with the request's body at
/// first, and from the first send on with what was sent.
struct Operation {
    /// Its action line, and its source line when it has one.
    lines: [Bytes; 2],
    /// The name it writes to, and the id or routing that selects its shard; `None` for one that is refused.
    target: Option<(String, String)>,
    /// The index uuid and shard number it writes to; `None` runs it here.
    shard: Option<(String, u32)>,
    /// The missing index it asks for (ADR 0124).
    creates: Option<String>,
}

impl Operation {
    /// The node holding the started primary of its shard in `state`; `None` runs it here.
    fn node(&self, state: &ClusterState) -> Option<Member> {
        let (uuid, number) = self.shard.as_ref()?;
        match state.shard(uuid, *number) {
            ShardState::Started(member) => Some(member.clone()),
            ShardState::Unassigned | ShardState::Initializing(_) => None,
        }
    }
}

/// The index uuid and shard number that a write of `routed` to `name` goes to now.
fn shard_of(engine: &Engine, (name, routed): &(String, String)) -> Option<(String, u32)> {
    let catalog = engine.catalog();
    let meta = catalog.get(&catalog.write_index(name).ok()?)?;
    let number = edgewit_core::routing::shard_of(routed, meta.settings.number_of_shards);
    Some((meta.uuid, number))
}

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
    let target = (default_index.as_deref(), routing(&parts.uri));
    let Some(operations) =
        split(context, &body, target.clone()).filter(|operations| !operations.is_empty())
    else {
        return run_here(context, Request::from_parts(parts, Body::from(body))).await;
    };
    let missing = operations
        .iter()
        .filter_map(|operation| operation.creates.as_deref());
    let missing: BTreeSet<&str> = missing.collect();
    let mut operations = if missing.is_empty() {
        operations
    } else {
        if let Err(response) = create_missing(context, &parts.headers, missing).await {
            return response;
        }
        // Now with the shards of the new indices.
        split(context, &body, target).unwrap_or_default()
    };
    let shards = operations
        .iter()
        .filter_map(|operation| operation.shard.as_ref());
    // Another client's write may have just created the index: its node must know it before it gets the operations.
    for uuid in shards.map(|(uuid, _)| uuid).collect::<BTreeSet<_>>() {
        placed(context, uuid).await;
    }
    drop(body);
    let from_client = parts.extensions.get::<FromClient>().is_some();
    let again = |item: &Value| moved(item) || !from_client && refused(item);
    let deadline = Instant::now() + RETRY_FOR;
    let mut items: Vec<Value> = vec![Value::Null; operations.len()];
    let mut pending: Vec<usize> = (0..operations.len()).collect();
    let mut took = 0;
    loop {
        let state = context.cluster.state();
        let answered = match send(context, &parts, &mut operations, &pending, &state).await {
            Ok(answered) => answered,
            Err(response) => return response,
        };
        took = took.max(answered.0);
        for (position, item) in answered.1 {
            if !again(&item) {
                operations[position].lines = [Bytes::new(), Bytes::new()];
            }
            items[position] = item;
        }
        pending.retain(|position| again(&items[*position]));
        if pending.is_empty() || Instant::now() >= deadline {
            break;
        }
        let mut states = context.cluster.subscribe();
        let pause = RETRY_PAUSE.min(deadline.saturating_duration_since(Instant::now()));
        let newer = states.wait_for(|now| now.version > state.version);
        // Sent again either way: the node may have been the one behind.
        let _ = tokio::time::timeout(pause, newer).await;
        // A rollover may have given the name another index meanwhile.
        for position in &pending {
            let operation = &mut operations[*position];
            if let Some(target) = &operation.target {
                operation.shard = shard_of(&context.engine, target);
            }
        }
    }
    let errors = items.iter().any(|item| {
        item.as_object()
            .and_then(|item| item.values().next())
            .is_some_and(|result| result.get("error").is_some())
    });
    let body = json!({"took": took, "errors": errors, "items": items});
    let mut response = Response::new(Body::from(body.to_string()));
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json; charset=UTF-8"),
    );
    response
}

/// The cluster state once it says where the shards of index `uuid` are and this node has applied it. The manager has a
/// new index in its catalog a moment before the state that places it, and another client's write may come in between.
pub(super) async fn placed(context: &Context, uuid: &str) -> Arc<ClusterState> {
    let mut states = context.cluster.subscribe();
    let placed = states.wait_for(|state| state.allocation.contains_key(uuid));
    // Without it in time, the caller finds the shard unassigned.
    let _ = tokio::time::timeout(ARRIVAL, placed).await;
    let state = context.cluster.state();
    // The state is there a moment before the shards it gives this node.
    context.cluster.wait_synced(state.version).await;
    state
}

/// Whether a create request was refused because the index exists.
async fn already_exists(response: Response) -> bool {
    if response.status() != StatusCode::BAD_REQUEST {
        return false;
    }
    let Ok(body) = to_bytes(response.into_body(), usize::MAX).await else {
        return false;
    };
    serde_json::from_slice::<Value>(&body)
        .is_ok_and(|body| body["error"]["type"] == "resource_already_exists_exception")
}

/// Creates the indices of `names` that a write asks for and that do not exist, on the cluster manager, and waits until
/// this node has them. Two nodes may ask for one at once: the manager creates it once, and the other finds it there. An
/// index the manager refuses stays missing, and the write itself reports why.
///
/// # Errors
///
/// The answer to give when no manager could be asked, or an index did not reach this node in time.
pub(super) async fn create_missing(
    context: &Arc<Context>,
    headers: &HeaderMap,
    names: impl IntoIterator<Item = &str>,
) -> Result<(), Response> {
    for name in names {
        if !wanted(&context.engine, &context.node.settings, name) {
            continue;
        }
        let Ok(uri) = creation_path(&context.engine, name).parse() else {
            continue;
        };
        let mut create = Request::new(Body::empty());
        *create.method_mut() = Method::PUT;
        *create.uri_mut() = uri;
        *create.headers_mut() = headers.clone();
        create.headers_mut().remove(header::CONTENT_LENGTH);
        let response = metadata(context, create).await;
        if response.status().is_server_error() {
            return Err(response);
        }
        // The other node's index may still be on its way here.
        if already_exists(response).await {
            let deadline = Instant::now() + ARRIVAL;
            while wanted(&context.engine, &context.node.settings, name) {
                if Instant::now() >= deadline {
                    return Err(unavailable("the new index has not reached this node yet"));
                }
                tokio::time::sleep(ARRIVAL_PAUSE).await;
            }
        }
    }
    Ok(())
}

/// The path that creates the index or, when its template says so, the data stream `name`.
pub(super) fn creation_path(engine: &Engine, name: &str) -> String {
    let encoded = crate::sm_jobs::encode(name);
    if engine.streams_by_template(name).unwrap_or(false) {
        format!("/_data_stream/{encoded}")
    } else {
        format!("/{encoded}")
    }
}

/// Sends the operations at `positions` to their nodes in `state`, all nodes at once. Returns the longest `took` and
/// each operation's item, or the first response that failed as a whole.
async fn send(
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

/// Whether the 429 `answer`, or a 429 item, is that of a node with too many writes in flight, which refuses before it
/// writes anything. Others, such as a cluster block's, are not.
fn nothing_written(answer: &Map<String, Value>) -> bool {
    answer.get("status") == Some(&StatusCode::TOO_MANY_REQUESTS.as_u16().into())
        && answer
            .get("error")
            .is_some_and(|error| error["type"] == "rejected_execution_exception")
}

/// Whether `item` was refused by a node with too many writes in flight.
fn refused(item: &Value) -> bool {
    item.as_object()
        .and_then(|item| item.values().next()?.as_object())
        .is_some_and(nothing_written)
}

/// Whether `item` failed because its node does not hold the shard's primary (any more): it goes to the new one.
fn moved(item: &Value) -> bool {
    let Some(error) = item
        .as_object()
        .and_then(|item| item.values().next())
        .and_then(|result| result.get("error"))
    else {
        return false;
    };
    not_primary(error)
}

/// Whether `error` says that a node refused a write because it does not hold the shard's primary.
pub(super) fn not_primary(error: &Value) -> bool {
    error["type"] == "unavailable_shards_exception"
        && error["reason"].as_str().is_some_and(|reason| {
            reason.ends_with("primary shard is not active")
                || reason.ends_with("no longer holds the primary")
        })
}

/// The operations of `body` with their shards, given the URL's index and `routing`, or `None` when the body does not
/// parse as `_bulk`.
fn split(
    context: &Context,
    body: &Bytes,
    (default_index, default_routing): (Option<&str>, Option<String>),
) -> Option<Vec<Operation>> {
    let mut lines = body
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace));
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
                let id = edgewit_core::id::document().ok()?;
                meta.insert("_id".to_owned(), Value::String(id.clone()));
                Some(id)
            }
            _ => None,
        };
        let routing = match meta.get("routing") {
            Some(Value::String(routing)) if !routing.is_empty() => Some(routing.clone()),
            _ => default_routing.clone(),
        };
        let target = id.map(|id| (index.clone(), routing.unwrap_or(id)));
        let shard = target
            .as_ref()
            .and_then(|target| shard_of(&context.engine, target));
        let creates = (kind != "delete" && shard.is_none())
            .then(|| index.clone())
            .filter(|index| wanted(&context.engine, &context.node.settings, index));
        let action = serde_json::to_vec(&action).ok()?;
        operations.push(Operation {
            lines: [
                action.into(),
                source.map_or_else(Bytes::new, |source| body.slice_ref(source)),
            ],
            target,
            shard,
            creates,
        });
    }
    Some(operations)
}

#[cfg(test)]
mod tests;
