//! `limits.max_body_bytes` (spec §6), OpenSearch's `http.max_content_length`: a request body larger than the limit
//! gets `413` with an empty body, as OpenSearch answers it.

use std::{
    error::Error as _,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use http_body_util::{BodyExt, LengthLimitError, Limited};

use crate::bulk::stream::is_stream;

pub mod breakers;
pub mod in_flight;

/// `router` with request bodies limited to `max_body_bytes`. A `Content-Length` over the limit is refused before the
/// body is read; a body without one (chunked) is refused once it passes the limit.
pub fn limit_body(router: Router, max_body_bytes: u64) -> Router {
    router.layer(middleware::from_fn_with_state(max_body_bytes, limit))
}

async fn limit(State(max): State<u64>, request: Request, next: Next) -> Response {
    // It has no end, and never more in memory than a batch and an operation.
    if is_stream(request.uri().path()) {
        return next.run(request).await;
    }
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > max) {
        return too_large();
    }
    let max = usize::try_from(max).unwrap_or(usize::MAX);
    let has_passed = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&has_passed);
    let limited = request.map(|body| {
        Body::new(Limited::new(body, max).map_err(move |err| {
            seen.fetch_or(err.is::<LengthLimitError>(), Ordering::Relaxed);
            err
        }))
    });
    let response = next.run(limited).await;
    // Buffering extractors answer an over-long body with their own 413 and a text body. Another 413, such as that of a
    // mail that is too long, says why.
    if response.status() == StatusCode::PAYLOAD_TOO_LARGE && has_passed.load(Ordering::Relaxed) {
        too_large()
    } else {
        response
    }
}

/// OpenSearch's answer: `413` and no body.
fn too_large() -> Response {
    StatusCode::PAYLOAD_TOO_LARGE.into_response()
}

/// Whether `err`, from reading a request body, means the body passed the limit.
#[must_use]
pub fn is_too_large(err: &axum::Error) -> bool {
    let mut source = err.source();
    while let Some(err) = source {
        if err.is::<LengthLimitError>() {
            return true;
        }
        source = err.source();
    }
    false
}

#[cfg(test)]
mod tests;
