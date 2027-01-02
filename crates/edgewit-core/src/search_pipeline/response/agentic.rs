//! `agentic_context`: shows how an agent came to the query of a search (ADR 0506).
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/agentic-context-processor/>

use serde_json::{Value, json};

use super::Step;
use crate::{error::IndexError, ingest::config::Config, search_pipeline::Context};

#[derive(Debug)]
struct Shows {
    steps: bool,
    query: bool,
}

/// Parses `agentic_context`: `agent_steps_summary` and `dsl_query`, whether to show them.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an option that is neither true nor false.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Shows {
        steps: config.boolean("agent_steps_summary", false)?,
        query: config.boolean("dsl_query", false)?,
    }))
}

impl Step for Shows {
    fn run(&self, answer: &mut Value, context: &mut Context<'_>) -> Result<(), IndexError> {
        let Some(written) = &context.state.written else {
            return Ok(());
        };
        let shown = written.shown(self.steps, self.query);
        if shown.is_empty() {
            return Ok(());
        }
        if !answer["ext"].is_object() {
            answer["ext"] = json!({});
        }
        for (name, text) in shown {
            answer["ext"][name] = text;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
