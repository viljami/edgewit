//! `limits.max_body_bytes`: 413 with no body over the limit, whether the client declares the length or not.

use axum::{
    Router,
    body::{Body, Bytes},
    http::{Request, StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use http_body_util::BodyExt;
use rstest::rstest;
use tower::ServiceExt;

use super::{in_flight, is_too_large, limit_body};

const MAX: u64 = 1024;

/// Reads the body frame by frame, as `_bulk` does.
async fn streamed(body: Body) -> axum::response::Response {
    let mut body = body;
    let mut length = 0;
    while let Some(frame) = body.frame().await {
        match frame {
            Ok(frame) => length += frame.into_data().map_or(0, |data| data.len()),
            Err(err) if is_too_large(&err) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
    }
    length.to_string().into_response()
}

/// With the bodies counted, as the server does.
fn app() -> Router {
    let router = Router::new()
        .route(
            "/buffered",
            post(|body: Bytes| async move { body.len().to_string() }),
        )
        .route("/streamed", post(streamed))
        .route(
            "/mail",
            post(|_: Bytes| async { (StatusCode::PAYLOAD_TOO_LARGE, "the mail is too long") }),
        )
        .layer(axum::extract::DefaultBodyLimit::disable());
    limit_body(in_flight::layer(router), MAX)
}

/// Sends `size` bytes to `path`, with a `Content-Length` when `declared`, else without one, like a chunked body.
async fn send(path: &str, size: usize, declared: bool) -> (StatusCode, Bytes) {
    let mut request = Request::post(path);
    if declared {
        request = request.header(header::CONTENT_LENGTH, size);
    }
    let request = request.body(Body::from(vec![b'x'; size])).expect("request");
    let response = app().oneshot(request).await.expect("infallible");
    let status = response.status();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, body)
}

#[rstest]
#[tokio::test]
async fn a_body_up_to_the_limit_is_read(
    #[values("/buffered", "/streamed")] path: &str,
    #[values(true, false)] declared: bool,
    #[values(0, 1024)] size: usize,
) {
    let (status, body) = send(path, size, declared).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, size.to_string());
}

#[rstest]
#[tokio::test]
async fn a_body_over_the_limit_gets_413_without_a_body(
    #[values("/buffered", "/streamed")] path: &str,
    #[values(true, false)] declared: bool,
) {
    let (status, body) = send(path, 1025, declared).await;

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(body.is_empty(), "{body:?}");
}

/// The request fits: what is too large is something else.
#[tokio::test]
async fn another_413_says_why() {
    let (status, body) = send("/mail", 1024, true).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body, "the mail is too long");

    let (status, body) = send("/mail", 1025, false).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(body.is_empty(), "{body:?}");
}
