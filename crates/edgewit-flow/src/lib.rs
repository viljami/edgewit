//! Workflows as OpenSearch's Flow Framework has them (ADR 0430). A [`template`] has a [`workflow`], whose nodes are the
//! [`steps`] that set up connectors, models, agents, pipelines and indices. [`check`] says whether it can be carried out and in
//! which order ([`graph`]), [`inputs`] gathers what a step gets, [`act`] says what it asks the API for, and [`change`] what a
//! changed template does again. The [`registry`] has the templates and the [`state`] of each. Nothing here does IO.

pub mod act;
pub mod cases;
pub mod change;
pub mod check;
pub mod graph;
pub mod inputs;
pub mod registry;
pub mod state;
pub mod steps;
pub mod template;
pub mod time;
pub mod workflow;

use serde_json::{Value, json};

/// Why something is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub reason: String,
}

impl Refusal {
    pub fn new(status: u16, reason: impl Into<String>) -> Self {
        Self {
            status,
            reason: reason.into(),
        }
    }

    /// One with status 400.
    pub fn bad(reason: impl Into<String>) -> Self {
        Self::new(400, reason)
    }

    /// That of a body that is no template.
    #[must_use]
    pub fn content() -> Self {
        Self::bad("IOException: template content invalid for specified Content-Type.")
    }

    /// The body of the answer.
    #[must_use]
    pub fn body(&self) -> Value {
        json!({"error": self.reason})
    }
}

#[cfg(test)]
mod tests;
