//! Notification channels as OpenSearch's notifications plugin models them (ADR 0194), without a network: which
//! configurations there are ([`config`], [`channels`]), what a channel gets for a message ([`message`]), what a request may send ([`event`]), what became of it ([`delivery`]), and how a mail
//! is handed to a mail server over a connection the caller opened ([`smtp`]).
//! <https://docs.opensearch.org/3.10/observing-your-data/notifications/api/>

pub mod channels;
pub mod config;
pub mod delivery;
pub mod event;
pub mod message;
pub mod smtp;

/// Why a request is refused: the answer's status, and the type and reason of its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub reason: String,
}

impl Refusal {
    /// A 400 for a body or a parameter that cannot be used.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self {
            status: 400,
            kind: "illegal_argument_exception",
            reason: reason.into(),
        }
    }

    /// What the plugin answers with a status of its own.
    #[must_use]
    pub fn status(status: u16, reason: impl Into<String>) -> Self {
        Self {
            status,
            kind: "status_exception",
            reason: reason.into(),
        }
    }
}
