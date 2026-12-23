//! What an OTLP client is answered: in the format it asked in, an `ExportMetricsServiceResponse`, or the
//! `google.rpc.Status` of a failure.
//! <https://opentelemetry.io/docs/specs/otlp/#otlphttp-response>

use axum::{
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use edgewit_metrics::{Tally, wire};

use super::Refusal;

/// How a request's body is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Protobuf,
    Json,
}

impl Format {
    /// What `Content-Type` says, if it is one of the two.
    pub fn of(headers: &HeaderMap) -> Option<Self> {
        let written = headers.get(CONTENT_TYPE)?.to_str().ok()?;
        let media_type = written.split(';').next().unwrap_or_default().trim();
        [Self::Protobuf, Self::Json]
            .into_iter()
            .find(|format| media_type.eq_ignore_ascii_case(format.media_type()))
    }

    const fn media_type(self) -> &'static str {
        match self {
            Self::Protobuf => "application/x-protobuf",
            Self::Json => "application/json",
        }
    }

    fn answer(self, status: StatusCode, protobuf: Vec<u8>, json: &Value) -> Response {
        let body = match self {
            Self::Protobuf => protobuf,
            Self::Json => json.to_string().into_bytes(),
        };
        (status, [(CONTENT_TYPE, self.media_type())], body).into_response()
    }

    /// The answer to a request whose data points were stored but for those `tally` counts.
    pub fn stored(self, tally: &Tally) -> Response {
        if tally.rejected == 0 {
            return self.answer(StatusCode::OK, Vec::new(), &json!({}));
        }
        let mut partial = Vec::new();
        wire::push_integer(&mut partial, 1, tally.rejected);
        wire::push_bytes(&mut partial, 2, tally.why.as_bytes());
        let mut protobuf = Vec::new();
        wire::push_bytes(&mut protobuf, 1, &partial);
        // A 64-bit integer is text in protobuf's JSON.
        let partial = json!({
            "rejectedDataPoints": tally.rejected.to_string(),
            "errorMessage": tally.why,
        });
        let json = json!({ "partialSuccess": partial });
        self.answer(StatusCode::OK, protobuf, &json)
    }

    pub fn refused(self, refusal: &Refusal) -> Response {
        let mut protobuf = Vec::new();
        wire::push_bytes(&mut protobuf, 2, refusal.reason.as_bytes());
        self.answer(
            refusal.status,
            protobuf,
            &json!({"message": refusal.reason}),
        )
    }
}
