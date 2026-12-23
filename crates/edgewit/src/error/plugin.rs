//! The refusals of plugins whose logic lives in a crate of its own.

use axum::http::StatusCode;
use edgewit_notifications::Refusal;

use super::{Detail, OpenSearchError};

impl From<Refusal> for OpenSearchError {
    fn from(refusal: Refusal) -> Self {
        Self {
            status: StatusCode::from_u16(refusal.status)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            kind: refusal.kind,
            ..Self::illegal_argument(refusal.reason)
        }
    }
}

impl From<edgewit_alerting::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_alerting::Refusal) -> Self {
        let cause = Self {
            kind: "exception",
            ..Self::illegal_argument(format!("{}: {}", refusal.cause, refusal.reason))
        };
        Self {
            status: StatusCode::from_u16(refusal.status)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            kind: "alerting_exception",
            detail: Some(Box::new(Detail {
                caused_by: Some(cause),
                ..Detail::default()
            })),
            ..Self::illegal_argument(refusal.reason)
        }
    }
}
