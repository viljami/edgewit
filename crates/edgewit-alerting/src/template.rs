//! The mustache templates of messages and queries, as OpenSearch renders them (ADR 0220): the source, and how much one
//! writes at most.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/actions/>

use edgewit_core::mustache::{self, Escape, Limits};
use serde_json::Value;

use crate::Refusal;

/// The longest text that a template writes, in bytes.
pub const LONGEST: usize = 1024 * 1024;

/// How many parts a template writes, each repetition counted.
const MOST_PARTS: u32 = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub source: String,
    template: mustache::Template,
}

impl Template {
    /// # Errors
    ///
    /// A tag or a section is not closed, or it uses a partial.
    pub fn parse(source: &str) -> Result<Self, Refusal> {
        let template = mustache::Template::parse(source, Escape::Json).map_err(|error| {
            Refusal::bad(format!("{} in the template [{source}]", error.reason))
        })?;
        Ok(Self {
            source: source.to_owned(),
            template,
        })
    }

    /// The template with the values of `model`, in at most `bytes`.
    ///
    /// # Errors
    ///
    /// The text is longer, or the template asks for an entry that a list does not have.
    pub fn render(&self, model: &Value, bytes: usize) -> Result<String, String> {
        let limits = Limits {
            parts: MOST_PARTS,
            bytes,
        };
        self.template
            .render(model, limits)
            .map_err(|error| error.reason)
    }
}

#[cfg(test)]
mod tests;
