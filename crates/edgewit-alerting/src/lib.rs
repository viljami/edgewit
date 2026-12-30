//! Alerting as OpenSearch's plugin does it (ADR 0195): what a monitor is ([`monitor`]), when it runs ([`schedule`]),
//! when its triggers fire ([`trigger`], [`run`]), how it finds new documents ([`documents`]), what one asks with PPL ([`ppl`]), what they say ([`template`]) what becomes of an alert
//! ([`alert`]), and what people write about it ([`comment`]). It does not search, send or keep anything, and it is told the time.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/index/>

pub mod action;
pub mod alert;
pub mod buckets;
pub mod comment;
pub mod condition;
pub mod documents;
pub mod fields;
pub mod find;
pub mod limits;
pub mod metrics;
pub mod monitor;
pub mod ppl;
pub mod run;
pub mod schedule;
pub mod template;
pub mod trigger;
pub mod workflow;

/// `at`, in milliseconds since 1970, as messages show a time.
fn time(at: i64) -> String {
    edgewit_core::date_render::render("strict_date_time", at)
}

/// The one cause that OpenSearch names as a kind of its own, without a reason.
pub const ILLEGAL_STATE: &str = "illegal_state_exception";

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

    /// A 400 for JSON that has another shape than the plugin reads.
    #[must_use]
    pub fn parsing(reason: impl Into<String>) -> Self {
        Self {
            cause: "org.opensearch.core.common.ParsingException",
            ..Self::bad(reason)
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
