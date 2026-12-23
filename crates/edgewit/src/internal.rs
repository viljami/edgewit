//! Requests of the node to an API of its own, so that its jobs do what a client's requests would.

use axum::{
    BoxError, Router,
    body::{Body, to_bytes},
    http::{Extensions, Method, Request, header},
};
use serde_json::Value;
use tower::ServiceExt as _;

/// A request that failed: its status and the reason of its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failed {
    pub status: u16,
    pub reason: String,
}

impl Failed {
    /// One that no answer came to.
    pub fn without_answer(reason: impl Into<BoxError>) -> Self {
        Self {
            status: 500,
            reason: reason.into().to_string(),
        }
    }
}

/// Sends a request to `router` and reads its JSON answer. A text is sent as it is, such as the lines of a `_bulk`.
pub(crate) async fn send(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, Failed> {
    send_with(router, method, path, body, Extensions::new()).await
}

/// [`send`] with `extensions` on the request.
pub(crate) async fn send_with(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
    extensions: Extensions,
) -> Result<Value, Failed> {
    let mut request = Request::builder().method(method).uri(path);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let body = body.map_or_else(Body::empty, |body| {
        Body::from(
            body.as_str()
                .map_or_else(|| body.to_string(), str::to_owned),
        )
    });
    let mut request = request.body(body).map_err(Failed::without_answer)?;
    request.extensions_mut().extend(extensions);
    let response = match router.oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(Failed::without_answer)?;
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(answer);
    }
    let reason = answer["error"]["reason"].as_str().map(str::to_owned);
    Err(Failed {
        status: status.as_u16(),
        reason: reason.unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned()),
    })
}
