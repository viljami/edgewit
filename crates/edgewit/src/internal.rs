//! Requests of the node to an API of its own, so that its jobs do what a client's requests would.

use std::sync::Arc;

use axum::{
    BoxError, Router,
    body::{Body, to_bytes},
    http::{Extensions, Method, Request, header},
};
use edgewit_security::user::User;
use serde_json::Value;
use tower::ServiceExt as _;

use crate::{
    node::Node,
    security::{self, RunAs},
};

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

/// `api`, which asks nobody to sign in, with the permissions that `user` has now, and what a request to it needs for
/// that. With security off, `api` as it is. `what` names what the user wrote, when nobody did.
pub(crate) fn as_user(
    node: &Node,
    api: &Router,
    user: Option<&User>,
    what: &str,
) -> Result<(Router, Extensions), Failed> {
    let mut extensions = Extensions::new();
    let forwarder = &node.forwarder;
    if !forwarder.secured {
        return Ok((api.clone(), extensions));
    }
    let layer = forwarder.security.get();
    let layer = layer.ok_or_else(|| Failed::without_answer("security is not ready"))?;
    let user = user.cloned().ok_or_else(|| {
        Failed::without_answer(format!(
            "the {what} was written while security was off: write it again"
        ))
    })?;
    let subject = layer.security.subject(&layer.security.config(), user, None);
    extensions.insert(RunAs(Arc::new(subject)));
    Ok((
        security::protect(api.clone(), Arc::clone(layer)),
        extensions,
    ))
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
