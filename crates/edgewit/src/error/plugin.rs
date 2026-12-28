//! The errors of plugins: refusals of those whose logic lives in a crate of its own, and sidecars that do not answer.

use axum::http::StatusCode;
use edgewit_alerting::workflow;
use edgewit_core::{error::IndexError, search::neural};
use edgewit_notifications::Refusal;

use super::{Detail, OpenSearchError};
use crate::internal::Failed;

impl OpenSearchError {
    /// A 502 for a sidecar plugin that did not answer (ADR 0051). OpenSearch has no such answer: its plugins run inside
    /// the node.
    #[must_use]
    pub fn plugin_unavailable(reason: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            kind: "plugin_unavailable_exception",
            reason: reason.into(),
            index: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }
}

impl OpenSearchError {
    /// An error of a kind that only a plugin has.
    pub(crate) fn plugin(status: StatusCode, kind: &'static str, reason: String) -> Self {
        Self {
            status,
            kind,
            ..Self::illegal_argument(reason)
        }
    }

    /// The error with the extra field `key`.
    #[must_use]
    pub(crate) fn with_metadata(mut self, key: &'static str, value: String) -> Self {
        let detail = self.detail.get_or_insert_with(Box::default);
        detail.metadata.push((key, value));
        self
    }

    /// The error with another reason; its cause keeps its own.
    #[must_use]
    pub(crate) fn saying(mut self, reason: String) -> Self {
        self.reason = reason;
        self
    }
}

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

impl From<edgewit_transform::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_transform::Refusal) -> Self {
        Self::from(Refusal {
            status: refusal.status,
            kind: refusal.kind,
            reason: refusal.reason,
        })
    }
}

impl From<edgewit_detector::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_detector::Refusal) -> Self {
        Self::from(Refusal {
            status: refusal.status,
            kind: refusal.kind,
            reason: refusal.reason,
        })
    }
}

impl From<Failed> for OpenSearchError {
    /// A request of the node to itself that failed.
    fn from(failed: Failed) -> Self {
        Self::from(Refusal {
            status: failed.status,
            kind: "status_exception",
            reason: failed.reason,
        })
    }
}

impl From<edgewit_alerting::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_alerting::Refusal) -> Self {
        let (kind, reason) = match refusal.cause {
            edgewit_alerting::ILLEGAL_STATE => (refusal.cause, String::new()),
            cause => ("exception", format!("{cause}: {}", refusal.reason)),
        };
        let cause = Self {
            kind,
            ..Self::illegal_argument(reason)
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

impl From<edgewit_siem::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_siem::Refusal) -> Self {
        let of = |kind| Self {
            status: StatusCode::from_u16(refusal.status)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            kind,
            ..Self::illegal_argument(refusal.reason.clone())
        };
        match refusal.kind {
            edgewit_siem::Kind::Argument => of("illegal_argument_exception"),
            edgewit_siem::Kind::Status => of("status_exception"),
            edgewit_siem::Kind::Plugin => of("security_analytics_exception"),
            edgewit_siem::Kind::Validation => of("action_request_validation_exception"),
            edgewit_siem::Kind::Wrapped => Self {
                detail: Some(Box::new(Detail {
                    cause: Some(of("status_exception")),
                    caused_by: Some(of("status_exception")),
                    ..Detail::default()
                })),
                ..of("security_analytics_exception")
            },
        }
    }
}

impl From<workflow::Refused> for OpenSearchError {
    fn from(refused: workflow::Refused) -> Self {
        match refused {
            workflow::Refused::Argument(reason) => Self::illegal_argument(reason),
            workflow::Refused::Validation(reason) => IndexError::validation(&reason).into(),
            workflow::Refused::Alerting(refusal) => refusal.into(),
        }
    }
}

impl From<edgewit_ml::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_ml::Refusal) -> Self {
        let cause = refusal.cause.map(|(kind, reason)| Self {
            kind,
            ..Self::illegal_argument(reason)
        });
        Self {
            status: StatusCode::from_u16(refusal.status)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            kind: refusal.kind,
            detail: cause.map(|cause| {
                Box::new(Detail {
                    caused_by: Some(cause),
                    ..Detail::default()
                })
            }),
            ..Self::illegal_argument(refusal.reason)
        }
    }
}

impl From<edgewit_ltr::Refusal> for OpenSearchError {
    fn from(refusal: edgewit_ltr::Refusal) -> Self {
        let caused_by = refusal.cause.map(|cause| Self::from(*cause));
        Self {
            kind: refusal.kind,
            detail: caused_by.map(|cause| {
                // OpenSearch finds the root of errors of its own kinds only, and this is one that it wraps in another.
                let is_root =
                    cause.kind == "parsing_exception" && refusal.kind.starts_with("x_content");
                Box::new(Detail {
                    cause: is_root.then(|| cause.clone()),
                    caused_by: Some(cause),
                    ..Detail::default()
                })
            }),
            ..Self::illegal_argument(refusal.reason)
        }
    }
}

/// A refusal as the failure of a part of the engine that waited for it, such as an ingest processor that asked a model.
impl From<OpenSearchError> for IndexError {
    fn from(refusal: OpenSearchError) -> Self {
        neural::refusal(refusal.kind, &refusal.reason, refusal.status.as_u16())
    }
}
