//! `indexed_shape` (ADR 0199), a `geo_shape` query whose shape is in a document, and `percolate` with the `id` of a document
//! (ADR 0240), the documents in a `more_like_this` ([`liked`]), and those with the values of a `terms` query ([`looked_up`]). A document is read before the search runs, by a `GET` of its own that goes the way of any other:
//! whichever node has the document, and only as far as the caller may read it. What was found then goes with the request.

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    error::{ErrorKind, IndexError, ResourceType},
    search::shape_query::indexed::{self, Place},
};
use edgewit_security::action::percent_decode;
use serde_json::Value;
use tower::ServiceExt;

use crate::{error::OpenSearchError, internal, limits::is_too_large, node::Node, sm_jobs::encode};

mod liked;
mod looked_up;

/// The type of the error for a closed index.
pub(crate) const CLOSED: &str = "index_closed_exception";

/// Where documents are read.
struct Reads {
    /// As the caller may read them.
    router: Router,
    node: Arc<Node>,
}

/// `router` behind this module. It goes outside users and roles, which check each `GET` too. Only what a feature store
/// has is read as `node` does (ADR 0347).
pub fn layer(router: Router, node: Arc<Node>) -> Router {
    let reads = Arc::new(Reads {
        router: router.clone(),
        node,
    });
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(reads, take))
}

async fn take(State(reads): State<Arc<Reads>>, request: Request, next: Next) -> Response {
    if !has_query(request.uri().path()) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let body = match to_bytes(body, usize::MAX).await {
        Ok(body) => body,
        Err(error) if is_too_large(&error) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let text = match std::str::from_utf8(&body) {
        Ok(text) if indexed::may_be_in(&body) => text,
        _ => return next.run(Request::from_parts(parts, body.into())).await,
    };
    let mut target = target(parts.uri.path());
    let filled = if parts.uri.path().ends_with("/_msearch") {
        let of_all = target.clone();
        let mut lines = Vec::new();
        for (at, line) in text.split('\n').enumerate() {
            // The line before a search names its indices.
            if at % 2 == 0 {
                target = named_by(line).unwrap_or_else(|| of_all.clone());
            }
            match fill(&reads, &parts, &target, line).await {
                Ok(line) => lines.push(line),
                Err(refused) => return refused,
            }
        }
        lines.join("\n")
    } else {
        match fill(&reads, &parts, &target, text).await {
            Ok(text) => text,
            Err(refused) => return refused,
        }
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    next.run(Request::from_parts(parts, filled.into())).await
}

/// Whether a request to `path` has a query in its body.
pub(crate) fn has_query(path: &str) -> bool {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(
        segments.as_slice(),
        [
            ..,
            "_search"
                | "_count"
                | "_msearch"
                | "_delete_by_query"
                | "_update_by_query"
                | "_asynchronous_search"
                | "_field_caps"
        ] | [.., "_validate", "query"]
            | [_, "_explain", _]
    )
}

/// The indices that a request to `path` is for; empty for all.
pub(crate) fn target(path: &str) -> String {
    let first = path.trim_matches('/').split('/').next().unwrap_or_default();
    if first.starts_with('_') && first != "_all" {
        return String::new();
    }
    percent_decode(first)
}

/// The indices that `header`, a line of a `_msearch`, names.
pub(crate) fn named_by(header: &str) -> Option<String> {
    let header: Value = serde_json::from_str(header).ok()?;
    match header.get("index")? {
        Value::Array(names) => {
            let names: Vec<&str> = names.iter().filter_map(Value::as_str).collect();
            Some(names.join(","))
        }
        name => name.as_str().map(str::to_owned),
    }
}

/// `text`, a search of `target`, with what it asks of documents; the answer to a caller who is not known.
async fn fill(reads: &Reads, parts: &Parts, target: &str, text: &str) -> Result<String, Response> {
    let mut found = Vec::new();
    for place in indexed::places(text) {
        if place.is_of_store() {
            let element = of_store(&reads.node, &place).await;
            reads.node.ltr.count(element.is_err());
            found.push((place, element));
            continue;
        }
        let router = &reads.router;
        let looked_up = match place.values() {
            Some(lookup) => looked_up::read(reads, parts, lookup).await?,
            None => None,
        };
        let shape = match (looked_up, place.words()) {
            (Some(values), _) => values,
            (None, Some(request)) => liked::read(router, parts, (&place, request), target).await?,
            (None, None) => read(router, parts, &place).await?,
        };
        found.push((place, shape));
    }
    Ok(indexed::fill(text, &found))
}

/// What a feature store has at `place`.
async fn of_store(node: &Node, place: &Place) -> Result<Value, IndexError> {
    let uri = format!("/{}/_doc/{}", encode(&place.index), encode(&place.id));
    let answer = match node.api.get() {
        Ok(api) => internal::answer(api, Method::GET, &uri, None).await,
        Err(failed) => Err(failed),
    };
    let (_, answer) = answer.map_err(OpenSearchError::from)?;
    match answer.get("error") {
        Some(error) => Err(refused_by(error, &place.index)),
        None => place.found_in(&answer),
    }
}

async fn read(
    reads: &Router,
    parts: &Parts,
    place: &Place,
) -> Result<Result<Value, IndexError>, Response> {
    if place.values().is_some() && place.id.is_empty() {
        return Ok(Err(IndexError::validation("id is missing")));
    }
    let mut uri = format!("/{}/_doc/{}", encode(&place.index), encode(&place.id));
    let mut params = Vec::new();
    if let Some(routing) = &place.routing {
        params.push(format!("routing={}", encode(routing)));
    }
    if !params.is_empty() {
        uri = format!("{uri}?{}", params.join("&"));
    }
    let mut request = Request::new(Body::empty());
    *request.method_mut() = Method::GET;
    *request.uri_mut() = uri.parse().unwrap_or_default();
    *request.headers_mut() = without_body(&parts.headers);
    *request.extensions_mut() = parts.extensions.clone();
    let answer = match reads.clone().oneshot(request).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    };
    if answer.status() == StatusCode::UNAUTHORIZED {
        return Err(answer);
    }
    let answer = to_bytes(answer.into_body(), usize::MAX).await;
    let answer: Value = answer
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok())
        .unwrap_or_default();
    if let Some(error) = answer.get("error") {
        return Ok(Err(refused_by(error, &place.index)));
    }
    Ok(place.found_in(&answer))
}

/// The headers of a request that has no body.
fn without_body(headers: &HeaderMap) -> HeaderMap {
    let mut headers = headers.clone();
    for name in [
        header::CONTENT_LENGTH,
        header::CONTENT_TYPE,
        header::TRANSFER_ENCODING,
        header::EXPECT,
    ] {
        headers.remove(name);
    }
    headers
}

/// The `error` that reading `index` was answered with.
pub(crate) fn refused_by(error: &Value, index: &str) -> IndexError {
    let root = error["root_cause"].get(0).unwrap_or(error);
    let part = |name: &str| root.get(name).and_then(Value::as_str).unwrap_or_default();
    match part("type") {
        "index_not_found_exception" => IndexError {
            resource_type: ResourceType::named(part("resource.type")),
            ..IndexError::not_found(index)
        },
        CLOSED => IndexError::closed(part("index"), part("index_uuid")),
        "security_exception" => IndexError::of(ErrorKind::SecurityException, part("reason")),
        _ => IndexError::illegal_argument(part("reason")),
    }
}

#[cfg(test)]
mod tests;
