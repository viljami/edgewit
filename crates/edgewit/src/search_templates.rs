//! Search templates (ADR 0220): `[/{index}]/_search/template` and `[/{index}]/_msearch/template`. The endpoint makes the
//! searches ([`endpoints`]), and [`layer`] then sends them as the `_search` or `_msearch` that a client would have sent: to
//! whichever nodes have the documents, and only as far as the caller may read them.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search-template/>

pub mod endpoints;

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Query, Request, State},
    http::{StatusCode, Uri, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::Value;
use tower::ServiceExt;

use crate::{filter_path, params, render};

/// The URL parameters that go on to the search. What the others say of it, the template says.
const SENT_ON: &[&str] = &[
    "allow_no_indices",
    "allow_partial_search_results",
    "ccs_minimize_roundtrips",
    "expand_wildcards",
    "ignore_throttled",
    "ignore_unavailable",
    "max_concurrent_searches",
    "max_concurrent_shard_requests",
    "pre_filter_shard_size",
    "preference",
    "pretty",
    "rest_total_hits_as_int",
    "routing",
    "scroll",
    "search_type",
    "typed_keys",
];

/// What an endpoint of [`endpoints`] made of its templates, in the extensions of its answer.
#[derive(Debug, Clone)]
struct Rendered {
    /// The body of the `_search` or `_msearch` to run.
    body: Bytes,
    /// The errors of the templates that made no search, by their position in a `_msearch/template`.
    refused: Vec<(usize, Value)>,
}

/// `router` behind this module. It goes outside users and roles, which check both the use of a template and its search.
pub fn layer(router: Router) -> Router {
    let searches = Arc::new(router.clone());
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(searches, run))
}

async fn run(State(searches): State<Arc<Router>>, request: Request, next: Next) -> Response {
    let Some(path) = searched_path(request.uri().path()).map(str::to_owned) else {
        return next.run(request).await;
    };
    let (parts, body) = request.into_parts();
    let mut answer = next.run(Request::from_parts(parts.clone(), body)).await;
    let Some(rendered) = answer.extensions_mut().remove::<Rendered>() else {
        return answer;
    };
    let query = Query::<Vec<(String, String)>>::try_from_uri(&parts.uri)
        .map_or_else(|_| Vec::new(), |Query(query)| query);
    let search = search(parts, &path, rendered.body);
    let answer = match Router::clone(&searches).oneshot(search).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    };
    if answer.status() != StatusCode::OK {
        return answer;
    }
    let is_pretty = params::boolean(&query, "pretty")
        .ok()
        .flatten()
        .unwrap_or(false);
    let answer = finish(
        answer,
        rendered.refused,
        path.ends_with("_msearch"),
        is_pretty,
    )
    .await;
    match params::last(&query, "filter_path") {
        Some(paths) => filter_path::filtered(answer, paths, is_pretty).await,
        None => answer,
    }
}

/// The path of the search that the template at `path` makes.
fn searched_path(path: &str) -> Option<&str> {
    let searched = path.strip_suffix("/template")?;
    let mut segments = searched.trim_start_matches('/').split('/').rev();
    let is_search = matches!(segments.next(), Some("_search" | "_msearch"));
    // At most an index before it.
    (is_search && segments.nth(1).is_none()).then_some(searched)
}

/// The search with `body` that the request of `parts` for a template makes.
fn search(mut parts: Parts, path: &str, body: Bytes) -> Request {
    let kept: Vec<&str> = parts
        .uri
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| SENT_ON.contains(&pair.split('=').next().unwrap_or_default()))
        .collect();
    let uri = format!("{path}?{}", kept.join("&"));
    parts.uri = uri.parse::<Uri>().unwrap_or_default();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Request::from_parts(parts, Body::from(body))
}

/// The answer of the search as one of a template: with its `status`, or with the errors of the `refused` templates among
/// the answers of the searches.
async fn finish(
    answer: Response,
    refused: Vec<(usize, Value)>,
    is_multiple: bool,
    is_pretty: bool,
) -> Response {
    if is_multiple && refused.is_empty() {
        return answer;
    }
    let (parts, body) = answer.into_parts();
    let Ok(bytes) = to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(parts, bytes.into());
    };
    if is_multiple {
        if let Some(Value::Array(responses)) = value.get_mut("responses") {
            for (at, error) in refused {
                responses.insert(at.min(responses.len()), error);
            }
        }
    } else if let Some(answer) = value.as_object_mut() {
        answer.insert("status".to_owned(), StatusCode::OK.as_u16().into());
    }
    render::json(&value, is_pretty)
}

#[cfg(test)]
mod tests;
