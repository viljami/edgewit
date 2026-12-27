//! `_bulk` in a cluster (ADR 0022): the coordinating node reads the operations, gives each one without an `_id` a
//! generated id, and sends each node the operations on its shards as one `_bulk`, all nodes at once. The items come
//! back in the request's order. The whole body is checked first, with the single node's parser and errors, so a
//! request that is refused writes nothing on any node.
//!
//! An operation whose node no longer holds its primary (the primary moved, or this node routed with an older cluster
//! state) is sent again once a newer state arrives, for up to the request's `timeout`, as OpenSearch retries a write on
//! its primary's new node. A node that is working on as many bytes of writes as it takes refuses its operations: a client
//! gets a 429 for each of them, and Edgewit's own writes, which no client sends again, are sent again here (ADR 0131).

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::{Query, Request},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{ClusterState, Member, state::ShardState};
use edgewit_core::{alias::routing::of_document, bulk::Parser, engine::Engine};
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use super::{
    ingest::Pipelines,
    route::{Context, metadata, percent_decode, rewritten, routing, unavailable},
};
use crate::{
    active_shards::WriteTimeout,
    auto_create::wanted,
    ingest::batch::{has_failed, in_order},
    params,
    pressure::FromClient,
    render,
    security::audit::carried,
};

/// How long to wait for a newer cluster state before sending such operations again anyway.
const RETRY_PAUSE: Duration = Duration::from_secs(1);

/// How long an index another node created may take to reach this node, and how often to look.
const ARRIVAL: Duration = Duration::from_secs(30);
const ARRIVAL_PAUSE: Duration = Duration::from_millis(20);

/// One operation. A bulk is held until every node has answered, so its lines share memory: with the request's body at
/// first, and from the first send on with what was sent.
struct Operation {
    /// Its action line, and its source line when it has one.
    lines: [Bytes; 2],
    target: Target,
    /// The index uuid and shard number it writes to; `None` runs it here.
    shard: Option<(String, u32)>,
    /// The missing index it asks for (ADR 0124).
    creates: Option<String>,
    /// The item of one that its pipelines ended: it is not sent.
    ended: Option<Value>,
    /// The place in the request of the operation it comes from: that of others too when its document was split.
    position: usize,
}

/// The name an operation writes to, and the id and routing that select its shard.
struct Target {
    name: String,
    id: String,
    routing: Option<String>,
}

impl Operation {
    fn ended(item: Value) -> Self {
        Self {
            lines: [Bytes::new(), Bytes::new()],
            target: Target {
                name: String::new(),
                id: String::new(),
                routing: None,
            },
            shard: None,
            creates: None,
            ended: Some(item),
            position: 0,
        }
    }

    /// The node holding the started primary of its shard in `state`; `None` runs it here.
    fn node(&self, state: &ClusterState) -> Option<Member> {
        let (uuid, number) = self.shard.as_ref()?;
        match state.shard(uuid, *number) {
            ShardState::Started(member) => Some(member.clone()),
            ShardState::Unassigned | ShardState::Initializing(_) => None,
        }
    }
}

/// The index uuid and shard number that a write to `target` goes to now.
fn shard_of(engine: &Engine, target: &Target) -> Option<(String, u32)> {
    let catalog = engine.catalog();
    let meta = catalog.get(&catalog.write_index(&target.name).ok()?)?;
    let placement = meta.settings.placement();
    // A routing that the alias refuses is answered here.
    let routing = of_document(&meta, &target.name, target.routing.as_deref()).ok()?;
    let number = placement.shard(&target.id, routing.as_deref());
    Some((meta.uuid, number))
}

/// Runs a `_bulk` request over the nodes.
pub async fn run(context: &Arc<Context>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Parsed {
        mut operations,
        split,
        ingest_took,
        pretty,
        timeout,
    } = match parsed(context, &mut parts, &body).await {
        Ok(parsed) => parsed,
        Err(refused) => return refused,
    };
    let missing = operations
        .iter()
        .filter_map(|operation| operation.creates.as_deref());
    let missing: BTreeSet<&str> = missing.collect();
    if !missing.is_empty() {
        if let Err(response) = create_missing(context, &parts.headers, missing).await {
            return response;
        }
        for operation in &mut operations {
            operation.shard = shard_of(&context.engine, &operation.target);
        }
    }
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
    let deadline = Instant::now() + timeout.limit;
    let mut pending: Vec<usize> = (0..operations.len())
        .filter(|&position| operations[position].ended.is_none())
        .collect();
    let mut items: Vec<Value> = operations
        .iter_mut()
        .map(|operation| operation.ended.take().unwrap_or_default())
        .collect();
    let mut took = 0;
    loop {
        let state = context.cluster.state();
        let answered = match send::send(context, &parts, &mut operations, &pending, &state).await {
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
            operation.shard = shard_of(&context.engine, &operation.target);
        }
    }
    for item in items.iter_mut().filter(|item| moved(item)) {
        say_timeout(item, &timeout);
    }
    let places = operations.iter().map(|operation| (operation.position, 0));
    let items = in_order(places.zip(items).collect(), &split);
    let errors = items.iter().any(has_failed);
    let ingest_took = ingest_took.map(|took| u64::try_from(took.as_millis()).unwrap_or(u64::MAX));
    let mut body = json!({
        "took": took + ingest_took.unwrap_or_default(),
        "errors": errors,
        "items": items,
    });
    if let Some(ingest_took) = ingest_took {
        body["ingest_took"] = ingest_took.into();
    }
    render::json(&body, pretty)
}

/// A `_bulk` request.
struct Parsed {
    operations: Vec<Operation>,
    /// The places in the request of those whose document was split.
    split: BTreeSet<usize>,
    /// How long their pipelines took, when any ran here.
    ingest_took: Option<Duration>,
    /// Whether its answer is.
    pretty: bool,
    /// How long it waits for the shards it writes to.
    timeout: WriteTimeout,
}

/// The request `parts` and `body` make, after its pipelines. From then on each operation says its own routing, so
/// `parts` say none.
///
/// # Errors
///
/// The answer of a single node to a request that it refuses as a whole.
async fn parsed(
    context: &Arc<Context>,
    parts: &mut Parts,
    body: &Bytes,
) -> Result<Parsed, Response> {
    let index = parts
        .uri
        .path()
        .trim_start_matches('/')
        .split_once('/')
        .map(|(index, _)| percent_decode(index));
    let Query(query) = Query::<Vec<(String, String)>>::try_from_uri(&parts.uri)
        .map_err(IntoResponse::into_response)?;
    crate::bulk::check(&parts.method, index.as_deref(), &parts.uri, &query)?;
    let pretty = render::is_pretty(&query)?;
    let parser = Parser::new(index)
        .with_alias_only(crate::bulk::alias_only(&query)?)
        .with_routing(routing(&parts.uri));
    let pipelines = super::ingest::of(context, parts).map(|ingest| Pipelines {
        ingest,
        requested: params::last(&query, "pipeline").map(str::to_owned),
    });
    let split = if let Some(pipelines) = pipelines {
        super::ingest::mark(&mut parts.headers);
        let (context, body) = (Arc::clone(context), body.clone());
        // Pipelines may work for long.
        let split = carried(move || split::split(&context, &body, parser, Some(&pipelines)));
        match tokio::task::spawn_blocking(split).await {
            Ok(split) => split?,
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        }
    } else {
        split::split(context, body, parser, None)?
    };
    if let Some(uri) = rewritten(&parts.uri, parts.uri.path(), &["routing"], &[]) {
        parts.uri = uri;
    }
    Ok(Parsed {
        operations: split.operations,
        split: split.several,
        ingest_took: split.ingest_took,
        pretty,
        timeout: WriteTimeout::parse(&query)?,
    })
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

/// Adds to the error of `item`, which found no active primary, how long that took.
fn say_timeout(item: &mut Value, timeout: &WriteTimeout) {
    let error = item
        .as_object_mut()
        .and_then(|item| item.values_mut().next()?.get_mut("error"));
    if let Some(Value::String(reason)) = error.and_then(|error| error.get_mut("reason")) {
        *reason = format!("{reason} Timeout: [{}]", timeout.shown);
    }
}

/// Whether `error` says that a node refused a write because it does not hold the shard's primary.
pub(super) fn not_primary(error: &Value) -> bool {
    error["type"] == "unavailable_shards_exception"
        && error["reason"].as_str().is_some_and(|reason| {
            reason.ends_with("primary shard is not active")
                || reason.ends_with("no longer holds the primary")
        })
}

mod send;
mod split;
#[cfg(test)]
mod tests;
