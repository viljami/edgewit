//! `POST /_prometheus/api/v1/write` (ADR 0190): what a Prometheus sends by remote write 1.0.
//! <https://prometheus.io/docs/specs/prw/remote_write_spec/>

use axum::{
    Extension,
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_metrics::remote_write;

use super::{Api, Refusal, TARGET, body::Coding, store::Writer};
use crate::state::AppState;

/// Handles `POST /_prometheus/api/v1/write`: stores the samples of a Prometheus in the data stream `metrics-otel-v1`.
///
/// # Errors
///
/// 400 when a sample cannot be stored, though the others are; 415 for remote write 2.0; and 503 when the request is to
/// be sent again.
#[utoipa::path(
    post,
    path = "/_prometheus/api/v1/write",
    request_body(content = Vec<u8>, content_type = "application/x-protobuf", description = "A `prometheus.WriteRequest` of Prometheus remote write 1.0, with `Content-Encoding: snappy`."),
    responses((status = 204, description = "Every sample is stored."))
)]
pub(super) async fn remote_write(
    State(state): State<AppState>,
    Extension(api): Extension<Api>,
    request: Request,
) -> Response {
    answer(write(&state, api, TARGET, request).await)
}

/// Handles `POST /{index}/_prometheus/api/v1/write`: stores the samples of a Prometheus in the index or data stream of
/// the path.
///
/// # Errors
///
/// Those of `POST /_prometheus/api/v1/write`.
#[utoipa::path(
    post,
    path = "/{index}/_prometheus/api/v1/write",
    params(("index" = String, Path, description = "The index, alias or data stream to write to. A missing one is created as a data stream.")),
    request_body(content = Vec<u8>, content_type = "application/x-protobuf", description = "A `prometheus.WriteRequest` of Prometheus remote write 1.0, with `Content-Encoding: snappy`."),
    responses((status = 204, description = "Every sample is stored."))
)]
pub(super) async fn remote_write_into(
    State(state): State<AppState>,
    Extension(api): Extension<Api>,
    Path(index): Path<String>,
    request: Request,
) -> Response {
    answer(write(&state, api, &index, request).await)
}

async fn write(state: &AppState, api: Api, target: &str, request: Request) -> Result<(), Refusal> {
    let (parts, body) = request.into_parts();
    if !is_version_1(&parts.headers) {
        let reason = "Content-Type must be [application/x-protobuf], for remote write 1.0";
        return Err(Refusal::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, reason));
    }
    let coding = Coding::of(&parts.headers, Coding::Snappy)?;
    let writer = Writer::new(state, api.0, target, &parts);
    let tally = writer
        .store(coding, body, |bytes, sink| remote_write::read(bytes, sink))
        .await?;
    if tally.rejected == 0 {
        return Ok(());
    }
    let reason = format!("samples not stored: {}; {}", tally.rejected, tally.why);
    Err(reason.into())
}

/// Whether `Content-Type` says remote write 1.0, which names no message or this one.
fn is_version_1(headers: &HeaderMap) -> bool {
    let written = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let mut parts = written.unwrap_or_default().split(';').map(str::trim);
    let protobuf = parts
        .next()
        .is_some_and(|media_type| media_type.eq_ignore_ascii_case("application/x-protobuf"));
    protobuf
        && parts.all(|part| !part.starts_with("proto=") || part == "proto=prometheus.WriteRequest")
}

/// A Prometheus logs the text of a failure. It sends a request again after a 5xx, but drops it after a 429 unless it is
/// set up not to, so a node that is busy answers 503.
fn answer(written: Result<(), Refusal>) -> Response {
    match written {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(Refusal { status, reason }) => {
            let status = match status {
                StatusCode::TOO_MANY_REQUESTS => StatusCode::SERVICE_UNAVAILABLE,
                other => other,
            };
            (status, reason).into_response()
        }
    }
}

#[cfg(test)]
mod tests;
