//! Requests on one document in a cluster: they run on the node that holds the primary of the document's shard.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::{Query, Request},
    http::{Method, StatusCode, Uri, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::ShardState};
use edgewit_core::{alias::routing::of_document, error::IndexError, settings::Level};
use serde_json::Value;
use tokio::time::Instant;

use super::{Context, forward, percent_decode, routing, run_here};
use crate::{
    active_shards::WriteTimeout,
    cluster::{
        bulk,
        ingest::{self, Ready},
    },
    documents::if_match,
    error::OpenSearchError,
};

/// How long to wait for the cluster state that made a node refuse a document, and how often to look.
const NEWER_STATE: Duration = Duration::from_secs(1);
const NEWER_STATE_PAUSE: Duration = Duration::from_millis(20);

/// A request on one document: on the node holding its shard, which for a write depends on its pipelines.
pub(super) async fn document(
    context: &Arc<Context>,
    request: Request,
    index: &str,
    id: &str,
) -> Response {
    match ingest::document(context, request, index, Some(id)).await {
        Ok(Ready {
            request,
            moved: None,
        }) => routed(context, request, index, id).await,
        Ok(Ready {
            request,
            moved: Some((index, id)),
        }) => routed(context, request, &index, &id).await,
        Err(answer) => answer,
    }
}

/// [`document`], after the pipelines of a write.
async fn routed(context: &Arc<Context>, request: Request, index: &str, id: &str) -> Response {
    let name = percent_decode(index);
    // As in OpenSearch, an update creates an index but no data stream.
    let updates = request.uri().path().contains("/_update/");
    if writes(request.method(), request.uri())
        && !alias_only(request.uri())
        && !(updates && context.engine.streams_by_template(&name).unwrap_or(false))
        && let Err(response) = bulk::create_missing(context, request.headers(), [&*name]).await
    {
        return response;
    }
    let name = if request.uri().path().contains("/_explain/") {
        // Which leaves the routing of an alias out, as in OpenSearch.
        let index = context.engine.catalog().single_index(&name);
        index.unwrap_or(name)
    } else {
        name
    };
    let routing = routing(request.uri());
    let selected = (id, routing.as_deref());
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // A write waits for an active primary, a read does not.
    let waits = match Waits::of(&parts) {
        Ok(waits) => waits,
        Err(refused) => return refused.into_response(),
    };
    if waits.is_some()
        && let Err(refused) = scaled(context, &name)
    {
        return OpenSearchError::from(refused).into_response();
    }
    let deadline = Instant::now()
        + waits
            .as_ref()
            .map_or(NEWER_STATE, |waits| waits.timeout.limit);
    let mut place = place(context, &name, selected).await;
    loop {
        let request = Request::from_parts(parts.clone(), Body::from(body.clone()));
        let response = match &place {
            // The node itself reports the missing index or alias as OpenSearch does.
            None => return run_here(context, request).await,
            Some((_, Some(member))) if member.id == context.cluster.local.id => {
                run_here(context, request).await
            }
            Some((_, Some(member))) => forward(context, member, request).await,
            Some((unavailable, None)) => {
                let response = OpenSearchError::from(unavailable.clone()).into_response();
                if waits.is_none() {
                    return response;
                }
                response
            }
        };
        let (response, refused) = not_active(response).await;
        if !refused {
            return response;
        }
        let look_until = deadline.min(Instant::now() + NEWER_STATE);
        let newer = moved(context, &name, selected, &place, look_until).await;
        if Instant::now() >= deadline {
            return match (waits, place) {
                (Some(waits), Some((unavailable, _))) => waits.over(unavailable).into_response(),
                _ => response,
            };
        }
        // Sent again to the same place too: the node asked may have been the one behind.
        place = newer.unwrap_or(place);
    }
}

/// Refuses a write to index `name` when it has only its search copies (ADR 0144): it has no primary to wait for.
fn scaled(context: &Context, name: &str) -> Result<(), IndexError> {
    let catalog = context.engine.catalog();
    let index = catalog.write_index(name).ok();
    match index.and_then(|index| catalog.get(&index)) {
        Some(meta) if meta.settings.blocks.is_search_only() => {
            meta.settings.allow_client(&meta.name, Level::Write)
        }
        _ => Ok(()),
    }
}

/// How a write waits for the primary of its shard.
struct Waits {
    timeout: WriteTimeout,
    updates: bool,
}

impl Waits {
    /// That of the request `parts`; `None` for a read.
    ///
    /// # Errors
    ///
    /// A 400 for a `timeout` that is not a time.
    fn of(parts: &Parts) -> Result<Option<Self>, OpenSearchError> {
        if parts.method != Method::DELETE && !writes(&parts.method, &parts.uri) {
            return Ok(None);
        }
        // The node that runs the request refuses a query that cannot be read.
        let query =
            Query::try_from_uri(&parts.uri).map_or_else(|_| Vec::new(), |Query(query)| query);
        Ok(Some(Self {
            timeout: WriteTimeout::parse(&query)?,
            updates: parts.uri.path().contains("/_update/"),
        }))
    }

    /// OpenSearch's error once the time is over and the shard is still `unavailable`.
    fn over(&self, unavailable: IndexError) -> OpenSearchError {
        let shown = &self.timeout.shown;
        let shard = unavailable
            .reason
            .strip_suffix(" primary shard is not active");
        let reason = match shard {
            Some(shard) if self.updates => format!(
                "{shard} [1] shardIt, [0] active : Timeout waiting for [{shown}], request: indices:data/write/update"
            ),
            _ => format!("{} Timeout: [{shown}]", unavailable.reason),
        };
        IndexError {
            reason,
            ..unavailable
        }
        .into()
    }
}

/// Where a document goes: the node with its shard's started primary, and the error to answer when there is none.
type Place = Option<(IndexError, Option<Member>)>;

/// A document's id and custom routing, which select its shard.
type Routed<'a> = (&'a str, Option<&'a str>);

/// Where the document that `routed` selects in `name` goes now; `None` when `name` has no index to write to.
async fn place(context: &Context, name: &str, (id, routing): Routed<'_>) -> Place {
    let catalog = context.engine.catalog();
    let meta = catalog
        .write_index(name)
        .or_else(|_| catalog.single_index(name))
        .ok()
        .and_then(|name| catalog.get(&name))?;
    // A routing that the alias refuses is answered here.
    let routing = of_document(&meta, name, routing).ok()?;
    let number = meta.settings.placement().shard(id, routing.as_deref());
    let state = bulk::placed(context, &meta.uuid).await;
    let member = match state.shard(&meta.uuid, number) {
        ShardState::Started(member) => Some(member.clone()),
        ShardState::Unassigned | ShardState::Initializing(_) => None,
    };
    Some((IndexError::shard_unavailable(&meta.name, number), member))
}

/// The other place the document goes to by now, when a rollover or a move of the primary overtook the request that
/// went to `old`: the node asked may have known of it before this one. `None` when it is still there at `deadline`.
async fn moved(
    context: &Context,
    name: &str,
    routed: Routed<'_>,
    old: &Place,
    deadline: Instant,
) -> Option<Place> {
    loop {
        let now = place(context, name, routed).await;
        if now != *old {
            return Some(now);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(NEWER_STATE_PAUSE).await;
    }
}

/// `response`, and whether it says that the node asked does not hold the primary, so nothing was written.
async fn not_active(response: Response) -> (Response, bool) {
    if response.status() != StatusCode::SERVICE_UNAVAILABLE {
        return (response, false);
    }
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, usize::MAX).await.unwrap_or_default();
    let refused =
        serde_json::from_slice::<Value>(&body).is_ok_and(|body| bulk::not_primary(&body["error"]));
    (Response::from_parts(parts, Body::from(body)), refused)
}

/// Whether a request on one document writes it, and may create its index (ADR 0124); a delete may not.
fn writes(method: &Method, uri: &Uri) -> bool {
    let reads = ["/_explain/", "/_termvectors/"];
    matches!(*method, Method::PUT | Method::POST)
        && !reads.iter().any(|read| uri.path().contains(read))
}

/// `POST /{index}/_doc`: the coordinating node picks the id, so it knows the shard, and sends it as a `PUT`.
pub(super) async fn auto_id(context: &Arc<Context>, request: Request, index: &str) -> Response {
    if conditional(request.uri()) {
        // Refused as on a single node: a document without an id has no version to compare with.
        return run_here(context, request).await;
    }
    let request = match ingest::document(context, request, index, None).await {
        Ok(Ready {
            request,
            moved: None,
        }) => request,
        Ok(Ready {
            request,
            moved: Some((index, id)),
        }) => return routed(context, request, &index, &id).await,
        Err(answer) => return answer,
    };
    let id = match edgewit_core::id::document() {
        Ok(id) => id,
        Err(err) => return OpenSearchError::from(IndexError::from(err)).into_response(),
    };
    let (mut parts, body) = request.into_parts();
    let mut query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    if creates_only(context, index, &query) {
        query.push_str(if query.is_empty() { "?" } else { "&" });
        query.push_str("op_type=create");
    }
    match format!("/{index}/_doc/{id}{query}").parse::<Uri>() {
        Ok(uri) => parts.uri = uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    }
    parts.method = Method::PUT;
    routed(context, Request::from_parts(parts, body), index, &id).await
}

/// Whether the write to `uri` must go through an alias, so that it creates no index (ADR 0303).
fn alias_only(uri: &Uri) -> bool {
    Query::<Vec<(String, String)>>::try_from_uri(uri)
        .is_ok_and(|Query(query)| crate::bulk::alias_only(&query).unwrap_or_default())
}

/// Whether the write to `uri` carries a condition, or one that cannot be read.
fn conditional(uri: &Uri) -> bool {
    Query::<Vec<(String, String)>>::try_from_uri(uri).map_or(true, |Query(query)| {
        if_match::parse(&query).map_or(true, |condition| condition != condition.unnamed())
    })
}

/// Whether a write to `index` under a generated id must say that it creates: a data stream takes no other. Nodes
/// that do not know `op_type` know no data streams either.
fn creates_only(context: &Context, index: &str, query: &str) -> bool {
    let name = percent_decode(index);
    let stated = query
        .trim_start_matches('?')
        .split('&')
        .any(|pair| pair.split('=').next() == Some("op_type"));
    if stated {
        return false;
    }
    let catalog = context.engine.catalog();
    catalog
        .write_index(&name)
        .ok()
        .and_then(|name| catalog.get(&name))
        .map_or_else(
            || context.engine.streams_by_template(&name).unwrap_or(false),
            |meta| meta.data_stream.is_some(),
        )
}
