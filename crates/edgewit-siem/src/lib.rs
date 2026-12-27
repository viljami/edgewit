//! Security analytics as OpenSearch's plugin does it (ADR 0423): what a detector is and which monitor it becomes
//! ([`detector`]), how its findings and alerts are looked for and shown ([`find`]), and which findings belong together
//! ([`correlation`], ADR 0424). The rules are `edgewit-sigma`, and the runs are those of `edgewit-alerting`. It does not
//! search, send or keep anything, and it is told the time.
//! <https://docs.opensearch.org/3.10/security-analytics/>

pub mod correlation;
pub mod detector;
pub mod find;

/// A request that is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: Kind,
    pub reason: String,
}

/// Which exception of OpenSearch says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An `illegal_argument_exception`.
    Argument,
    /// A `status_exception`.
    Status,
    /// A `status_exception` inside one of the plugin.
    Wrapped,
    /// One of the plugin.
    Plugin,
    /// An `action_request_validation_exception`.
    Validation,
}

impl Refusal {
    /// A 400 for something that cannot be read or used.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self::new(400, Kind::Argument, reason)
    }

    #[must_use]
    pub fn new(status: u16, kind: Kind, reason: impl Into<String>) -> Self {
        Self {
            status,
            kind,
            reason: reason.into(),
        }
    }
}

impl From<edgewit_alerting::Refusal> for Refusal {
    fn from(refusal: edgewit_alerting::Refusal) -> Self {
        Self::new(refusal.status, Kind::Argument, refusal.reason)
    }
}

impl From<edgewit_sigma::Refused> for Refusal {
    fn from(refused: edgewit_sigma::Refused) -> Self {
        Self::new(400, Kind::Plugin, refused.reason())
    }
}
