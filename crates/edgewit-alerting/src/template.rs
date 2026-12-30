//! The mustache templates of messages and queries, as OpenSearch renders them (ADR 0220): the source, and how much one
//! writes at most.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/actions/>

use edgewit_core::{
    mustache::{self, Escape, Limits},
    painless::Definition,
};
use serde_json::{Map, Value, json};

use crate::Refusal;

/// The language, as requests name it.
pub const MUSTACHE: &str = "mustache";

/// The longest text that a template writes, in bytes.
pub const LONGEST: usize = 1024 * 1024;

/// How many parts a template writes, each repetition counted.
const MOST_PARTS: u32 = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub source: String,
    read: mustache::Template,
    /// What it can name besides `ctx`.
    params: Map<String, Value>,
}

impl Template {
    /// # Errors
    ///
    /// A tag or a section is not closed, or it uses a partial.
    pub fn parse(source: &str) -> Result<Self, Refusal> {
        let read = mustache::Template::parse(source, Escape::Json).map_err(|error| {
            Refusal::bad(format!("{} in the template [{source}]", error.reason))
        })?;
        Ok(Self {
            source: source.to_owned(),
            read,
            params: Map::new(),
        })
    }

    /// The template of `script`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::parse`].
    pub fn of(script: &Definition) -> Result<Self, Refusal> {
        Ok(Self {
            params: serde_json::from_str(script.params()).unwrap_or_default(),
            ..Self::parse(script.named())?
        })
    }

    /// The script that it was made of.
    #[must_use]
    pub fn script(&self) -> Value {
        let mut script = json!({"source": self.source, "lang": MUSTACHE});
        if !self.params.is_empty() {
            script["params"] = json!(self.params);
        }
        script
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
        let known = model.as_object().filter(|_| !self.params.is_empty());
        let all = known.map(|model| {
            let mut all = self.params.clone();
            all.extend(model.clone());
            Value::Object(all)
        });
        self.read
            .render(all.as_ref().unwrap_or(model), limits)
            .map_err(|error| error.reason)
    }
}

#[cfg(test)]
mod tests;
