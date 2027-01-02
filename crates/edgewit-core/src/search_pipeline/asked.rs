//! What an agent said that was asked for a query (ADR 0506).

use serde_json::{Map, Value, json};

/// The query that an agent wrote, and how it came to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The body of a search.
    pub query: String,
    /// What it did, in its own words.
    pub steps: Option<String>,
    /// The conversation that the question is part of now.
    pub memory: Option<String>,
    /// The index that it chose.
    pub index: Option<String>,
}

impl Written {
    /// As the server hands it over.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"query": self.query, "steps": self.steps, "memory": self.memory, "index": self.index})
    }

    /// Reads [`Self::to_value`].
    pub(super) fn read(value: &Value) -> Self {
        let text = |name: &str| {
            let text = value[name].as_str().filter(|text| !text.trim().is_empty());
            text.map(str::to_owned)
        };
        Self {
            query: text("query").unwrap_or_default(),
            steps: text("steps"),
            memory: text("memory"),
            index: text("index"),
        }
    }

    /// What the `ext` of an answer shows of it: the steps and the query only when they are wanted.
    pub(super) fn shown(&self, with_steps: bool, with_query: bool) -> Map<String, Value> {
        let parts = [
            (
                "agent_steps_summary",
                self.steps.as_ref().filter(|_| with_steps),
            ),
            ("memory_id", self.memory.as_ref()),
            ("dsl_query", with_query.then_some(&self.query)),
        ];
        let parts = parts.into_iter();
        let parts = parts.filter_map(|(name, text)| Some((name.to_owned(), text?.clone().into())));
        parts.collect()
    }
}
