//! Index transforms as OpenSearch's index management plugin does them (ADR 0321): what a transform is
//! ([`definition`], [`group`]), when it runs ([`schedule`]), what it searches and which documents it makes of the
//! answers ([`page`], [`changed`]), the index it writes to ([`target`]) and how far it is ([`state`]). It does not
//! search or keep anything, and it is told the time.
//! <https://docs.opensearch.org/3.10/im-plugin/index-transforms/index/>

pub mod changed;
pub mod definition;
pub mod group;
pub mod page;
pub mod schedule;
pub mod state;
pub mod target;

/// A request that is refused: its status, the type of the error, and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub reason: String,
}

impl Refusal {
    /// A 400 for a definition that cannot be read or used.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self {
            status: 400,
            kind: "illegal_argument_exception",
            reason: reason.into(),
        }
    }

    /// One of the plugin's own, with `status`.
    #[must_use]
    pub fn status(status: u16, reason: impl Into<String>) -> Self {
        Self {
            status,
            kind: "status_exception",
            reason: reason.into(),
        }
    }
}
