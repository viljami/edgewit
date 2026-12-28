//! A line in the log for each request, and one for its answer, at the level `trace` (ADR 0455). The cluster setting
//! `logger.org.opensearch.http.HttpTracer` turns them on, and `http.tracer.include` and `http.tracer.exclude` say for which
//! paths.

use std::{
    net::SocketAddr,
    sync::{
        PoisonError, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use axum::{
    Router,
    body::HttpBody,
    extract::{ConnectInfo, Request},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    middleware::{self, Next},
    response::Response,
};
use edgewit_core::catalog::glob_matches;
use tracing::Level;

use crate::opaque_id;

/// What the lines are written for.
pub(super) const TARGET: &str = "edgewit::logging::requests";

/// Only the requests to these paths are logged; all, if there are none.
pub(crate) const INCLUDE: &str = "http.tracer.include";
/// The requests to these are not.
pub(crate) const EXCLUDE: &str = "http.tracer.exclude";

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Patterns of paths.
#[derive(Debug, Default)]
struct Paths {
    include: Vec<String>,
    exclude: Vec<String>,
}

static PATHS: RwLock<Paths> = RwLock::new(Paths {
    include: Vec::new(),
    exclude: Vec::new(),
});

impl Paths {
    fn has(&self, path: &str) -> bool {
        let fits = |pattern: &String| glob_matches(pattern, path);
        (self.include.is_empty() || self.include.iter().any(fits)) && !self.exclude.iter().any(fits)
    }
}

/// Logs the requests to the paths that fit one of `include`, or any path if that is empty, and none of `exclude`.
pub(crate) fn set(include: Vec<String>, exclude: Vec<String>) {
    *PATHS.write().unwrap_or_else(PoisonError::into_inner) = Paths { include, exclude };
}

/// `router` with the requests to it logged.
pub fn layer(router: Router) -> Router {
    router.layer(middleware::from_fn(log))
}

async fn log(request: Request, next: Next) -> Response {
    let is_wanted = tracing::enabled!(target: TARGET, Level::TRACE)
        && PATHS
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .has(&request.uri().to_string());
    if !is_wanted {
        return next.run(request).await;
    }
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let id = named(request.headers());
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    let peer = peer.map_or_else(|| "unknown".to_owned(), |peer| peer.0.to_string());
    let (method, uri) = (request.method(), request.uri());
    tracing::trace!(target: TARGET, "[{number}][{id}][{method}][{uri}] received request from [{peer}]");
    let started = Instant::now();
    let response = next.run(request).await;
    let answer = answered(&response);
    let took = started.elapsed().as_millis();
    tracing::trace!(target: TARGET, "[{number}][{id}]{answer} sent response to [{peer}] after [{took}ms]");
    response
}

/// The client's name for the request, and what a proxy called it if it did.
fn named(headers: &HeaderMap) -> String {
    let text = |header: &str| {
        let name = headers.get(header)?;
        Some(String::from_utf8_lossy(name.as_bytes()).into_owned())
    };
    let id = text(opaque_id::HEADER).unwrap_or_else(|| "null".to_owned());
    match text(opaque_id::REQUEST) {
        Some(request) => format!("{id}][{request}"),
        None => id,
    }
}

/// The status, the type and the length of the answer, as OpenSearch writes them.
fn answered(response: &Response) -> String {
    let status = response.status();
    let kind = response.headers().get(CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or("null");
    let length = response.body().size_hint().exact();
    let length = length.map_or_else(|| "null".to_owned(), |length| length.to_string());
    format!(
        "[{}][{}][{kind}][{length}]",
        name_of(status),
        status.as_u16()
    )
}

/// `NOT_FOUND` for 404.
fn name_of(status: StatusCode) -> String {
    let name = status.canonical_reason().unwrap_or("UNKNOWN");
    name.to_ascii_uppercase().replace([' ', '-'], "_")
}

#[cfg(test)]
mod tests;
