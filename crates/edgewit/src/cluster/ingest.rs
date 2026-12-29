//! Ingest pipelines in a cluster (ADR 0157). The node that a client asks runs the pipelines of a write, and only then
//! looks which shard the document goes to: a pipeline may change its index, id and routing. The node with the shard gets
//! the document as the pipelines left it, marked with [`DONE`], and runs none.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::{Query, Request},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_core::bulk::{Operation, Payload};
use serde_json::Value;

use super::route::{Context, percent_decode, rewritten};
use crate::{
    auto_create::AutoCreate,
    ccr,
    documents::{
        dropped, if_match,
        index::{self, IndexRequest},
        op_type::{self, Mode},
    },
    indices::blocking,
    ingest::{
        Ingest, Stage,
        batch::{Batch, Place, in_order},
        models::Asker,
    },
    pressure::FromClient,
    reindex::ndjson,
    render,
    security::Caller,
    sm_jobs::encode,
};

/// The transport header of a write whose pipelines ran.
pub const DONE: &str = "x-edgewit-ingested";

/// The first version whose nodes know [`DONE`]. Until every node does, the node with the shard runs the pipelines, and
/// none may move a document.
pub const SINCE: (u64, u64) = (7, 13);

/// Whether the pipelines of the write with `headers` ran.
#[must_use]
pub fn is_done(headers: &HeaderMap) -> bool {
    headers.contains_key(DONE)
}

/// Marks the write with `headers` as one whose pipelines ran.
pub(super) fn mark(headers: &mut HeaderMap) {
    headers.insert(DONE, HeaderValue::from_static("true"));
}

/// The pipelines for a write that this node coordinates; `None` when they ran, or when the node with the shard runs them.
pub(super) fn of(context: &Context, parts: &Parts) -> Option<Ingest> {
    // A write of a job has no user whose rights could be checked, and a replayed one is as its leader wrote it.
    let from_client = parts.extensions.get::<FromClient>().is_some();
    if !from_client
        || is_done(&parts.headers)
        || ccr::is_replay(&parts.headers)
        || !context.cluster.state().all_have(SINCE)
    {
        return None;
    }
    let caller = parts.extensions.get::<Caller>();
    Some(Ingest {
        pipelines: Arc::clone(&context.node.pipelines),
        stage: Stage::Unrouted,
        auto_create: AutoCreate::coordinating(&context.node.settings),
        caller: caller.map(|caller| Arc::clone(&caller.0)),
        held: parts.extensions.get().cloned(),
        models: Asker(Arc::clone(&context.node)),
    })
}

/// A request on one document, ready to be routed.
pub(super) struct Ready {
    pub request: Request,
    /// The index (as in a path) and id it goes to, when its pipelines were asked.
    pub moved: Option<(String, String)>,
}

/// Runs the pipelines of `request` if it indexes document `id` (`None`: it gets one) of `index`, as in its path.
///
/// # Errors
///
/// The answer to a request that ends here: refused, failed in a pipeline, or dropped by one.
pub(super) async fn document(
    context: &Arc<Context>,
    request: Request,
    index: &str,
    id: Option<&str>,
) -> Result<Ready, Response> {
    let (mut parts, body) = request.into_parts();
    let endpoint = parts.uri.path().split('/').nth(2).unwrap_or_default();
    let mode = if endpoint == "_create" {
        Mode::Create
    } else {
        Mode::Index
    };
    let indexes = matches!(parts.method, Method::PUT | Method::POST)
        && matches!(endpoint, "_doc" | "_create");
    let Some(ingest) = indexes.then(|| of(context, &parts)).flatten() else {
        let request = Request::from_parts(parts, body);
        return Ok(Ready {
            request,
            moved: None,
        });
    };
    let endpoint = endpoint.to_owned();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    let Query(query) = Query::try_from_uri(&parts.uri).map_err(IntoResponse::into_response)?;
    let request = IndexRequest {
        method: parts.method.clone(),
        index: percent_decode(index),
        id: id.map(str::to_owned),
        uri: parts.uri.clone(),
        query,
        body,
    };
    let asked = request.asked(mode)?;
    let (mode, pretty) = (asked.mode, asked.pretty);
    let engine = Arc::clone(&context.engine);
    let ready = blocking(move || request.ready(&asked, &ingest, &engine)).await?;
    let (index, id, routing, source) = match ready {
        index::Ready::Write {
            index,
            id,
            routing,
            source,
        } => (encode(&index), id, routing, source),
        index::Ready::Split(batch) => return Err(split(context, parts, batch, pretty).await),
        index::Ready::Dropped(index, id) => {
            return Err(render::json(&dropped(&index, &id), pretty));
        }
    };
    let mut adds = Vec::new();
    if let Some(routing) = &routing {
        adds.push(("routing", routing.as_str()));
    }
    if mode == Mode::Create {
        adds.push((op_type::PARAM, "create"));
    }
    let path = format!("/{index}/{endpoint}/{}", encode(&id));
    parts.uri = rewritten(&parts.uri, &path, &["routing", op_type::PARAM], &adds)
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
    parts.method = Method::PUT;
    parts.headers.remove(header::CONTENT_LENGTH);
    mark(&mut parts.headers);
    Ok(Ready {
        request: Request::from_parts(parts, Body::from(source)),
        moved: Some((index, id)),
    })
}

/// Writes `batch`, the parts of the one document of a request with `parts`, as a `_bulk`: they go to several shards.
async fn split(context: &Arc<Context>, mut parts: Parts, batch: Batch, pretty: bool) -> Response {
    let drops = [if_match::PARAMS, &["routing", "pipeline", op_type::PARAM]].concat();
    let Some(uri) = rewritten(&parts.uri, "/_bulk", &drops, &[]) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    parts.uri = uri;
    parts.method = Method::POST;
    parts.headers.remove(header::CONTENT_LENGTH);
    mark(&mut parts.headers);
    let done = batch.done.into_iter();
    let mut items: Vec<(Place, Value)> = done.map(|(at, done)| (at, done.render())).collect();
    if !batch.write.is_empty() {
        let (places, operations): (Vec<Place>, Vec<Operation>) = batch.write.into_iter().unzip();
        let body = Body::from(ndjson(&operations));
        let answer = super::bulk::run(context, Request::from_parts(parts, body)).await;
        if answer.status() != StatusCode::OK {
            return answer;
        }
        let body = to_bytes(answer.into_body(), usize::MAX).await;
        let mut answer: Value = body
            .ok()
            .and_then(|body| serde_json::from_slice(&body).ok())
            .unwrap_or_default();
        if let Value::Array(written) = answer["items"].take() {
            items.extend(places.into_iter().zip(written));
        }
    }
    let item = in_order(items, &batch.split).pop();
    index::split_response(item.unwrap_or_default(), pretty)
}

/// The pipelines of a `_bulk` request.
pub(super) struct Pipelines {
    pub ingest: Ingest,
    /// The `pipeline` parameter: that of an operation whose action names none.
    pub requested: Option<String>,
}

/// What the pipelines of a `_bulk` request took.
pub(super) struct Spent {
    /// How long they ran, when any did.
    pub took: Option<Duration>,
    /// The bytes that its documents may still be split into.
    pub room: usize,
}

/// What the pipelines made of an operation.
pub(super) enum Ran {
    /// The operation to write, with its source when a pipeline ran.
    Write(Box<Operation>, Option<String>),
    /// The update to write, with the documents that pipelines left.
    Updated(Box<Operation>),
    /// Its document was split: the operation and source of each part, or its item when it ends here.
    Split(Vec<Result<(Operation, String), Value>>),
    /// The item of one that ends here: it failed, or was dropped.
    Ended(Value),
}

impl Pipelines {
    /// Runs the pipelines of `operations`, and adds what they took to `spent`: what became of each, in order.
    pub(super) fn run(
        &self,
        context: &Context,
        operations: Vec<Operation>,
        spent: &mut Spent,
    ) -> Vec<Ran> {
        let before: Vec<(String, Option<String>)> = operations
            .iter()
            .map(|operation| (operation.index.clone(), operation.id.clone()))
            .collect();
        let requested = self.requested.as_deref();
        let engine = &context.engine;
        let batch = self
            .ingest
            .operations_in(engine, operations, requested, &mut spent.room);
        let has_run = batch.took.is_some();
        if let Some(more) = batch.took {
            spent.took = Some(spent.took.unwrap_or_default() + more);
        }
        let each = batch.each(before.len()).into_iter().zip(before);
        each.map(|(batch, before)| self.became(context, batch, &before, has_run))
            .collect()
    }

    /// What the pipelines made of the operation on `before`, an index and an id: `batch`. `has_run` says whether any ran.
    fn became(
        &self,
        context: &Context,
        mut batch: Batch,
        (index, id): &(String, Option<String>),
        has_run: bool,
    ) -> Ran {
        let moved = batch
            .write
            .iter()
            .any(|(_, now)| now.index != *index || now.id != *id);
        if moved {
            batch = batch.checked(&context.engine, &self.ingest.auto_create);
        }
        if !batch.split.is_empty() {
            let ended = batch.done.into_iter();
            let ended = ended.map(|(place, done)| (place, Err(done.render())));
            let written = batch.write.into_iter().map(|(place, mut operation)| {
                let source = taken(&mut operation);
                (place, Ok((operation, source)))
            });
            let mut parts: Vec<_> = written.chain(ended).collect();
            parts.sort_by_key(|(place, _)| *place);
            return Ran::Split(parts.into_iter().map(|(_, part)| part).collect());
        }
        if let Some((_, done)) = batch.done.pop() {
            return Ran::Ended(done.render());
        }
        match batch.write.pop() {
            Some((_, operation)) if has_run && matches!(operation.payload, Payload::Update(_)) => {
                Ran::Updated(Box::new(operation))
            }
            Some((_, mut operation)) => {
                let source = has_run.then(|| taken(&mut operation));
                Ran::Write(
                    Box::new(operation),
                    source.filter(|source| !source.is_empty()),
                )
            }
            None => Ran::Ended(Value::Null),
        }
    }
}

/// Takes the source out of `operation`; empty when it has none.
fn taken(operation: &mut Operation) -> String {
    match &mut operation.payload {
        Payload::Source(source) => std::mem::take(source),
        _ => String::new(),
    }
}
