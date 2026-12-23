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
        dropped,
        index::{self, IndexRequest},
        op_type::{self, Mode},
    },
    indices::blocking,
    ingest::{Ingest, Stage},
    pressure::FromClient,
    render,
    security::Caller,
    sm_jobs::encode,
};

/// The transport header of a write whose pipelines ran.
pub const DONE: &str = "x-edgewit-ingested";

/// The first version whose nodes know [`DONE`]. Until every node does, the node with the shard runs the pipelines, and
/// none may move a document.
pub const SINCE: (u64, u64) = (7, 14);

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
    context: &Context,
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

/// The pipelines of a `_bulk` request.
pub(super) struct Pipelines {
    pub ingest: Ingest,
    /// The `pipeline` parameter: that of an operation whose action names none.
    pub requested: Option<String>,
}

impl Pipelines {
    /// Runs the pipelines of `operation`, and adds the time they took to `took`. Returns the operation to write, with
    /// its source when a pipeline ran.
    ///
    /// # Errors
    ///
    /// The item of an operation that ends here: it failed, or was dropped.
    pub(super) fn run(
        &self,
        context: &Context,
        operation: Operation,
        took: &mut Option<Duration>,
    ) -> Result<(Operation, Option<String>), Value> {
        let (index, id) = (operation.index.clone(), operation.id.clone());
        let requested = self.requested.as_deref();
        let mut batch = self
            .ingest
            .operations(&context.engine, vec![operation], requested);
        let ran = batch.took.is_some();
        if let Some(more) = batch.took {
            *took = Some(took.unwrap_or_default() + more);
        }
        let moved = batch
            .write
            .first()
            .is_some_and(|(_, now)| now.index != index || now.id != id);
        if moved {
            batch.check_ids();
            batch.create_missing(&context.engine, &self.ingest.auto_create);
        }
        if let Some((_, done)) = batch.done.pop() {
            return Err(done.render());
        }
        let Some((_, mut operation)) = batch.write.pop() else {
            return Err(Value::Null);
        };
        let source = match &mut operation.payload {
            Payload::Source(source) if ran => Some(std::mem::take(source)),
            _ => None,
        };
        Ok((operation, source))
    }
}
