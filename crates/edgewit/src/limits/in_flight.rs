//! `network.breaker.inflight_requests.limit` (ADR 0457): a node counts the bodies of the requests that it works on, and
//! answers 429 to one that would take them past the limit instead of keeping it in memory.
//!
//! A request counts from its headers (its `Content-Length`) until its answer, and one without a length (chunked) as it
//! arrives. What an administrator needs to see and to change is counted too, but never refused.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::{
    Router,
    body::{Body, HttpBody},
    extract::Request,
    http::{Method, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    breaker::kinds::{Held, IN_FLIGHT},
    error::IndexError,
};
use futures_util::{StreamExt, stream};

use crate::{bulk::stream::is_stream, error::OpenSearchError, pressure::discard};

/// How OpenSearch calls a body in the refusal.
const WHAT: &str = "<http_request>";

/// `router`, which clients call, with their bodies counted.
pub fn layer(router: Router) -> Router {
    router.layer(middleware::from_fn(count))
}

async fn count(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    // It has no end, and never more in memory than a batch and an operation.
    if is_stream(path) {
        return next.run(request).await;
    }
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse().ok());
    if is_always_let_in(request.method(), path) {
        let _held = IN_FLIGHT.count(declared.unwrap_or(0));
        return next.run(request).await;
    }
    let mut held = IN_FLIGHT.count(0);
    if let Err(refused) = held.grow(declared.unwrap_or(0), WHAT) {
        discard(&mut request.into_body().into_data_stream()).await;
        return OpenSearchError::from(refused).into_response();
    }
    if declared.is_some() || request.body().is_end_stream() {
        let response = next.run(request).await;
        drop(held);
        return response;
    }
    let refusal = Arc::new(OnceLock::new());
    let held = Arc::new(Mutex::new(held));
    let request = request.map(|body| counted(body, Arc::clone(&held), Arc::clone(&refusal)));
    let response = next.run(request).await;
    // Whatever the handler made of the body that broke off.
    match refusal.get() {
        Some(refused) => OpenSearchError::from(refused.clone()).into_response(),
        None => response,
    }
}

/// `body`, counted on `held` as it arrives. Past the limit it breaks off, and `refusal` holds why.
fn counted(body: Body, held: Arc<Mutex<Held>>, refusal: Arc<OnceLock<IndexError>>) -> Body {
    Body::from_stream(stream::try_unfold(
        (body.into_data_stream(), held, refusal),
        |(mut chunks, held, refusal)| async move {
            let Some(chunk) = chunks.next().await.transpose()? else {
                return Ok(None);
            };
            let length = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
            let grown = held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .grow(length, WHAT);
            if let Err(refused) = grown {
                discard(&mut chunks).await;
                let reason = refused.reason.clone();
                let _ = refusal.set(refused);
                return Err(axum::Error::new(std::io::Error::other(reason)));
            }
            Ok(Some((chunk, (chunks, held, refusal))))
        },
    ))
}

/// Whether OpenSearch answers `method path` however full the node is: what shows its state, its tasks and its settings,
/// and what frees memory.
fn is_always_let_in(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let is_read = matches!(*method, Method::GET | Method::HEAD);
    match parts[..] {
        ["" | "_nodes" | "_stats"]
        | ["_cluster", "health" | "state" | "stats", ..]
        | ["_nodes" | "_stats" | "_tasks", ..]
        | ["_remote", "info"]
        | [_, "_stats", ..]
        | ["_cat", "cluster_manager" | "master"]
            if is_read =>
        {
            !matches!(parts[..], ["_tasks", _, ..])
        }
        ["_cluster", "settings"] => is_read || *method == Method::PUT,
        ["_tasks", "_cancel"]
        | ["_tasks", _, "_cancel"]
        | ["_cache", "clear"]
        | [_, "_cache", "clear"]
        | ["_filecache" | "_blockcache", "prune"]
        | ["_nodes", "reload_secure_settings"]
        | ["_nodes", _, "reload_secure_settings"] => *method == Method::POST,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
