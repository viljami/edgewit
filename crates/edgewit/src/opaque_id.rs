//! `X-Opaque-Id`: a client's own name for a request, which comes back in the answer's headers and shows in the tasks that
//! the request started, so that a slow one can be traced to who asked.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/#x-opaque-id>

use axum::{
    Router,
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue},
    middleware::{self, Next},
    response::Response,
};

/// The header, as OpenSearch shows it in a task.
pub const HEADER: &str = "X-Opaque-Id";

tokio::task_local! {
    static CURRENT: HeaderValue;
}

/// `router` with the header kept for the tasks of each request and sent back.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(keep))
}

async fn keep(request: Request, next: Next) -> Response {
    let Some(id) = request.headers().get(HEADER).cloned() else {
        return next.run(request).await;
    };
    let mut response = CURRENT.scope(id.clone(), next.run(request)).await;
    response.headers_mut().insert("x-opaque-id", id);
    response
}

/// `call` for another thread, where [`current`] stays what it is here.
pub fn carried<T>(call: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let id = CURRENT.try_with(Clone::clone).ok();
    move || match id {
        Some(id) => CURRENT.sync_scope(id, call),
        None => call(),
    }
}

/// [`carried`] for `work` that goes on in a task of its own.
pub fn carried_on<F: Future>(work: F) -> impl Future<Output = F::Output> {
    let id = CURRENT.try_with(Clone::clone).ok();
    async move {
        match id {
            Some(id) => CURRENT.scope(id, work).await,
            None => work.await,
        }
    }
}

/// The header for a request to another node, which does a part of the one that runs here.
#[must_use]
pub fn headers() -> HeaderMap {
    let id = CURRENT.try_with(Clone::clone).ok();
    id.map(|id| (HeaderName::from_static("x-opaque-id"), id))
        .into_iter()
        .collect()
}

/// The name that the client gave the request which runs here.
#[must_use]
pub fn current() -> Option<String> {
    CURRENT
        .try_with(|id| String::from_utf8_lossy(id.as_bytes()).into_owned())
        .ok()
}

#[cfg(test)]
mod tests;
