//! Alerting as OpenSearch's plugin does it (ADR 0195): what a monitor is ([`monitor`]), when it runs ([`schedule`]),
//! when its triggers fire ([`trigger`], [`run`]), what they say ([`template`]) and what becomes of an alert
//! ([`alert`]). It does not search, send or keep anything, and it is told the time.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/index/>

pub mod action;
pub mod alert;
pub mod buckets;
mod fields;
pub mod find;
pub mod monitor;
pub mod run;
pub mod schedule;
pub mod template;
pub mod trigger;

/// A request that is refused: an `alerting_exception` with its status, its reason, and the Java exception that the
/// plugin names as its cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub cause: &'static str,
    pub reason: String,
}

impl Refusal {
    /// A 400 for something that cannot be read or used.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self {
            status: 400,
            cause: "java.lang.IllegalArgumentException",
            reason: reason.into(),
        }
    }

    /// One with `status`.
    #[must_use]
    pub fn status(status: u16, reason: impl Into<String>) -> Self {
        Self {
            status,
            cause: "org.opensearch.OpenSearchStatusException",
            reason: reason.into(),
        }
    }
}
