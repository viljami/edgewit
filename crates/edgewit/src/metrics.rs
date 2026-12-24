//! Metrics straight from devices: `POST /_otlp/v1/metrics` takes what an OpenTelemetry SDK or Collector sends (ADR 0175),
//! and `POST /_prometheus/api/v1/write` what a Prometheus does (ADR 0190), so none has to run a Data Prepper or a
//! Logstash beside Edgewit.
//!
//! A request becomes a `_bulk` that creates one document for each data point, in the data stream [`TARGET`] or in the
//! index the path names. That `_bulk` goes through the node's own API, so ingest pipelines, a cluster's shards, blocks
//! and the limits on writes mean the same as for any client's.

mod answer;
mod batch;
mod body;
mod remote_write;
mod store;
mod template;

use std::sync::Arc;

use axum::{
    Extension, Router,
    extract::{Path, Request, State},
    http::{Method, StatusCode},
    response::Response,
};
use edgewit_core::error::IndexError;
use edgewit_metrics::otlp;
use tokio::sync::Semaphore;
use utoipa_axum::{router::OpenApiRouter, routes};

pub use edgewit_security::action::METRICS as TARGET;

use crate::{documented, state::AppState};
use answer::Format;
use body::Coding;

/// The node's API as its clients call it, for a handler that makes a request of its own. In a cluster it reaches every
/// node.
#[derive(Debug, Clone)]
struct Api {
    router: Router,
    /// How many requests are read at the same time: as many as there are cores, for reading keeps one busy and takes a
    /// multiple of what it reads in memory.
    turns: Arc<Semaphore>,
}

/// `router`, whose metrics handlers write through `router` itself.
pub(crate) fn layer(router: Router) -> Router {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let api = Api {
        router: router.clone(),
        turns: Arc::new(Semaphore::new(cores)),
    };
    router.layer(Extension(api))
}

pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(otlp_metrics)))
        .routes(documented(&[Method::POST], routes!(otlp_metrics_into)))
        .routes(documented(
            &[Method::POST],
            routes!(remote_write::remote_write),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(remote_write::remote_write_into),
        ))
}

/// Why none of a request's metrics were stored.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    status: StatusCode,
    reason: String,
}

impl Refusal {
    fn new(status: StatusCode, reason: impl Into<String>) -> Self {
        Self {
            status,
            reason: reason.into(),
        }
    }
}

/// A request that cannot be read.
impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self::new(StatusCode::BAD_REQUEST, reason)
    }
}

impl From<IndexError> for Refusal {
    fn from(error: IndexError) -> Self {
        let reason = error.reason.clone();
        Self::new(crate::error::OpenSearchError::from(error).status(), reason)
    }
}

/// Handles `POST /_otlp/v1/metrics`: stores OpenTelemetry metrics in the data stream `metrics-otel-v1`.
///
/// # Errors
///
/// Those of OTLP over HTTP: 415 for a body that is neither protobuf nor JSON, 400 for one that cannot be read, and 429
/// or 503 for one to send again. Data points that cannot be stored are counted in a 200.
#[utoipa::path(
    post,
    path = "/_otlp/v1/metrics",
    request_body(content = Vec<u8>, content_type = "application/x-protobuf", description = "An OTLP `ExportMetricsServiceRequest`, in protobuf or (`application/json`) JSON, as it is or with `Content-Encoding: gzip`."),
    responses((status = 200, description = "An OTLP `ExportMetricsServiceResponse`; `partial_success` counts the data points that were not stored."))
)]
async fn otlp_metrics(
    State(state): State<AppState>,
    Extension(api): Extension<Api>,
    request: Request,
) -> Response {
    export(&state, api, TARGET, request).await
}

/// Handles `POST /{index}/_otlp/v1/metrics`: stores OpenTelemetry metrics in the index or data stream of the path.
///
/// # Errors
///
/// Those of `POST /_otlp/v1/metrics`.
#[utoipa::path(
    post,
    path = "/{index}/_otlp/v1/metrics",
    params(("index" = String, Path, description = "The index, alias or data stream to write to. A missing one is created as a data stream.")),
    request_body(content = Vec<u8>, content_type = "application/x-protobuf", description = "An OTLP `ExportMetricsServiceRequest`, in protobuf or (`application/json`) JSON, as it is or with `Content-Encoding: gzip`."),
    responses((status = 200, description = "An OTLP `ExportMetricsServiceResponse`; `partial_success` counts the data points that were not stored."))
)]
async fn otlp_metrics_into(
    State(state): State<AppState>,
    Extension(api): Extension<Api>,
    Path(index): Path<String>,
    request: Request,
) -> Response {
    export(&state, api, &index, request).await
}

async fn export(state: &AppState, api: Api, target: &str, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Some(format) = Format::of(&parts.headers) else {
        let reason = "Content-Type must be [application/x-protobuf] or [application/json]";
        let refusal = Refusal::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, reason);
        return Format::Json.refused(&refusal);
    };
    let coding = match Coding::of(&parts.headers, Coding::Gzip) {
        Ok(coding) => coding,
        Err(refusal) => return format.refused(&refusal),
    };
    let writer = store::Writer::new(state, api, target, &parts);
    let stored = writer.store(coding, body, move |bytes, sink| {
        let now = store::now();
        match format {
            Format::Protobuf => otlp::from_protobuf(bytes, now, sink),
            Format::Json => otlp::from_json(bytes, now, sink),
        }
    });
    match stored.await {
        Ok(tally) => format.stored(&tally),
        Err(refusal) => format.refused(&refusal),
    }
}
