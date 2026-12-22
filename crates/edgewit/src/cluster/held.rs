//! A node's part of a scroll over the nodes of a cluster (ADR 0094). The coordinating node asks each node holding
//! searched shards to open a context over them, pinned as they are now, and then for each page; the node runs the
//! query phase in its context and answers partials, which the coordinating node reduces as it reduces any search.
//! Each shard keeps its place among every shard of the scroll, so `_shard_doc` orders the hits of all nodes.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    restrict,
    search::{
        partial::{self, ShardPartial},
        pinned, request,
        request::SearchRequest,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Cluster,
    route::Context as Node,
    search::{ShardSearch, failed},
};
use crate::{
    contexts::{self, Context, Contexts, Scroll},
    error::OpenSearchError,
    security::{identity::Identity, restrictions::Reader},
};

pub mod route;

/// The transport endpoint.
pub const PATH: &str = "/_cluster_internal/held";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(120);

/// What a coordinating node asks of a node's contexts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Ask {
    /// Opens a context over this node's `search.shards`, each at its place in `places`, owned by `owner`: a scroll,
    /// whose first page it runs, or a point in time.
    Open {
        search: ShardSearch,
        places: Vec<usize>,
        identity: Option<Identity>,
        owner: Option<String>,
        keep_ms: u64,
        scroll: bool,
    },
    /// Runs `search` in context `number`, renewing its keep-alive: a scroll's page after the sort values `after`
    /// (JSON), or a search of a point in time.
    Page {
        number: u64,
        search: ShardSearch,
        after: Option<String>,
        keep_ms: Option<u64>,
    },
    /// Frees contexts.
    Free(Vec<u64>),
}

/// A node's answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Answer {
    Opened {
        number: u64,
        partials: Vec<ShardPartial>,
    },
    Page(Vec<ShardPartial>),
    /// How many shard contexts were freed.
    Freed(usize),
    /// The error, as the HTTP API renders it.
    Failed {
        status: u16,
        body: String,
    },
}

/// Sends `ask` to `member`, this node in process.
///
/// # Errors
///
/// The node's error, or 503 when it does not answer.
pub async fn send(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    member: &Member,
    ask: Ask,
) -> Result<Answer, Response> {
    let answer = if member.id == cluster.local.id {
        let (engine, contexts) = (Arc::clone(engine), Arc::clone(&cluster.contexts));
        let layer = cluster.security.get().cloned();
        tokio::task::spawn_blocking(move || run(&engine, &contexts, layer.as_deref(), ask))
            .await
            .map_err(|_| failed(500, "a shard search panicked".to_owned()))?
    } else {
        let body = postcard::to_allocvec(&ask).map_err(|err| failed(500, err.to_string()))?;
        let reply = cluster
            .client
            .send(
                &member.transport,
                Method::POST,
                PATH,
                &HeaderMap::new(),
                Bytes::from(body),
                TIMEOUT,
            )
            .await
            .map_err(|err| failed(503, err.to_string()))?;
        if !reply.status.is_success() {
            return Err(failed(
                reply.status.as_u16(),
                String::from_utf8_lossy(&reply.body).into_owned(),
            ));
        }
        postcard::from_bytes(&reply.body).map_err(|err| failed(500, err.to_string()))?
    };
    match answer {
        Answer::Failed { status, body } => Err(failed(status, body)),
        answer => Ok(answer),
    }
}

/// The transport endpoint: runs a coordinating node's ask on this node's contexts.
pub async fn endpoint(State(node): State<Arc<Node>>, body: Bytes) -> Response {
    let Ok(ask) = postcard::from_bytes::<Ask>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (engine, contexts) = (Arc::clone(&node.engine), Arc::clone(&node.cluster.contexts));
    let layer = node.cluster.security.get().cloned();
    let answer =
        tokio::task::spawn_blocking(move || run(&engine, &contexts, layer.as_deref(), ask)).await;
    match answer.map(|answer| postcard::to_allocvec(&answer)) {
        Ok(Ok(bytes)) => bytes.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn run(
    engine: &Engine,
    contexts: &Contexts,
    layer: Option<&crate::security::Layer>,
    ask: Ask,
) -> Answer {
    let result = match ask {
        Ask::Open {
            search,
            places,
            identity,
            owner,
            keep_ms,
            scroll,
        } => {
            let reader = match (identity, layer) {
                (None, _) => Ok(Reader::default()),
                (Some(identity), Some(layer)) => Ok(Reader::of(identity.subject(layer))),
                // Without the security layer the user's restrictions cannot be rebuilt: refused, never run in full.
                (Some(_), None) => Err(IndexError::illegal_argument(
                    "security is not ready on this node",
                )),
            };
            reader.and_then(|reader| {
                let held = (&search, places.as_slice(), keep_ms, scroll);
                open(engine, contexts, (&reader, owner), held)
            })
        }
        Ask::Page {
            number,
            search,
            after,
            keep_ms,
        } => page(contexts, number, &search, after.as_deref(), keep_ms).map(Answer::Page),
        Ask::Free(numbers) => Ok(Answer::Freed(
            numbers
                .into_iter()
                .filter_map(|number| contexts.remove(number))
                .map(|context| context.targets.len())
                .sum(),
        )),
    };
    result.unwrap_or_else(|err| {
        let error = OpenSearchError::from(err);
        Answer::Failed {
            status: error.status().as_u16(),
            body: error.body().to_string(),
        }
    })
}

fn open(
    engine: &Engine,
    contexts: &Contexts,
    (reader, owner): (&Reader, Option<String>),
    (search, places, keep_ms, scroll): (&ShardSearch, &[usize], u64, bool),
) -> Result<Answer, IndexError> {
    let wanted: HashSet<(String, u32)> = search.shards.iter().cloned().collect();
    let (targets, filters) = engine.copy_targets(&search.index, &wanted)?;
    let restrictions = reader.restrictions(targets.iter().map(|(meta, _)| meta))?;
    let (targets, filters) = restrict::apply(targets, filters, &restrictions);
    let place_of: HashMap<&(String, u32), usize> =
        search.shards.iter().zip(places.iter().copied()).collect();
    let places = targets
        .iter()
        .map(|(meta, shard)| {
            place_of
                .get(&(meta.uuid.clone(), shard.number()))
                .copied()
                .unwrap_or(0)
        })
        .collect();
    let scroll = scroll.then(|| Scroll {
        request: SearchRequest::default(),
        after: None,
        sorted: false,
    });
    let mut context = Context::open(targets, filters, Duration::from_millis(keep_ms), scroll);
    context.places = places;
    context.part = true;
    context.owner = owner;
    let partials = if context.scroll.is_some() {
        phase(&context, search, None)?
    } else {
        Vec::new()
    };
    let id = contexts.insert(context)?;
    let number = contexts::scroll_id(&id).or_else(|_| contexts::pit_id(&id))?;
    Ok(Answer::Opened { number, partials })
}

fn page(
    contexts: &Contexts,
    number: u64,
    search: &ShardSearch,
    after: Option<&str>,
    keep_ms: Option<u64>,
) -> Result<Vec<ShardPartial>, IndexError> {
    let context = contexts
        .touch(number, keep_ms.map(Duration::from_millis))
        .ok_or_else(|| contexts::missing(number))?;
    let after = after.and_then(|after| serde_json::from_str::<Vec<Value>>(after).ok());
    phase(&context, search, after)
}

/// The query phase of `search` in `context`: for a scroll page, with the tie-breaker and after `after`.
fn phase(
    context: &Context,
    search: &ShardSearch,
    after: Option<Vec<Value>>,
) -> Result<Vec<ShardPartial>, IndexError> {
    let body = request::body(&search.body)?;
    let mut parsed = request::search(body.as_ref(), search.from, search.size)?;
    parsed.filters.clone_from(&context.filters);
    if context.scroll.is_some() {
        crate::search::scroll::tie_break(&mut parsed);
    }
    if after.is_some() {
        parsed.search_after = after;
        parsed.aggs = None;
    }
    pinned::with(&context.pins, || {
        partial::placed_phase(&context.targets, &context.places, &parsed)
    })
}

#[cfg(test)]
mod tests;
