//! The refusals of plugins whose logic lives in a crate of its own.

use axum::http::StatusCode;
use edgewit_notifications::Refusal;

use super::OpenSearchError;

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
