//! `X-Opaque-Id`: a client's own name for a request, which comes back in the answer's headers and shows in the tasks that
//! the request started, so that a slow one can be traced to who asked.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/#x-opaque-id>

use axum::{
    Router,
    extract::Request,
    http::HeaderValue,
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

/// The name that the client gave the request which runs here.
#[must_use]
pub fn current() -> Option<String> {
    CURRENT
        .try_with(|id| String::from_utf8_lossy(id.as_bytes()).into_owned())
        .ok()
}

#[cfg(test)]
mod tests;
