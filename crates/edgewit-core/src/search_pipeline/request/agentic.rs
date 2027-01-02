//! `agentic_query_translator`: an agent writes the query for the question of an `agentic` query (ADR 0506).
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/agentic-query-translator-processor/>

use fancy_regex::Regex;
use serde_json::{Map, Value, json};

use super::Step;
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, models::Wish},
    json_tree,
    search::{
        agentic::{Agentic, NAME},
        request,
    },
    search_pipeline::{State, asked::Written},
};

/// How long the id of an agent or a model, and the query of an agent, may be.
const LONGEST_ID: usize = 100;
const LONGEST_QUERY: usize = 10_000;

/// What a search with a question may not have, by the names that it has in the body.
const OTHERS: [&str; 8] = [
    "aggs",
    "aggregations",
    "sort",
    "highlight",
    "post_filter",
    "suggest",
    "rescore",
    "collapse",
];

#[derive(Debug)]
struct Translator {
    agent: String,
    embedding: Option<String>,
}

/// Parses `agentic_query_translator`: `agent_id` and `embedding_model_id`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` without an agent, and a 400 for what is no id.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let agent = config.string("agent_id")?;
    if agent.trim().is_empty() {
        let why = "agent_id is required for agentic_query_translator processor";
        return Err(IndexError::illegal_argument(why));
    }
    check("agent_id", &agent)?;
    let embedding = config.opt_string("embedding_model_id")?;
    if let Some(model) = &embedding {
        if model.trim().is_empty() {
            let why = "embedding_model_id cannot be empty or whitespace-only";
            return Err(IndexError::illegal_argument(why));
        }
        check("embedding_model_id", model)?;
    }
    Ok(Box::new(Translator { agent, embedding }))
}

/// Refuses an `id`, the option `name`, that nothing can have.
fn check(name: &str, id: &str) -> Result<(), IndexError> {
    if id.encode_utf16().count() > LONGEST_ID {
        let why = format!("{name} exceeds maximum length of {LONGEST_ID} characters");
        return Err(IndexError::illegal_argument(why));
    }
    let is_known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if !id.chars().all(is_known) {
        let why =
            format!("{name} must contain only alphanumeric characters, hyphens, and underscores");
        return Err(IndexError::illegal_argument(why));
    }
    Ok(())
}

/// The question that `body` has as its query.
fn question(body: &Map<String, Value>) -> Result<Option<Agentic>, IndexError> {
    let Some(asked) = body.get("query").and_then(|query| query.get(NAME)) else {
        return Ok(None);
    };
    let node = json_tree::parse(&asked.to_string()).map_err(IndexError::parse)?;
    Agentic::read(&node).map(Some)
}

/// Whether `value`, the option of a search, asks for something.
fn is_asked(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        _ => true,
    }
}

/// `query` with `5` for `5.0`: models of Java's libraries write numbers so.
fn whole_numbers(query: &str) -> String {
    let pattern = Regex::new(r"(?<![0-9A-Za-z.])(-?\d+)\.0+(?![0-9Ee.])").ok();
    let cut = pattern.and_then(|pattern| {
        let cut = pattern.try_replacen(query, 0, "$1").ok()?;
        Some(cut.into_owned())
    });
    cut.unwrap_or_else(|| query.to_owned())
}

/// How far a search with an agent came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Finding the agent, and whether it can be asked this.
    Info,
    /// Running it.
    Run,
}

/// The error of a search whose `agent` failed at `step` because of `why`.
#[must_use]
pub fn failed(agent: &str, step: Phase, why: IndexError) -> IndexError {
    let what = match step {
        Phase::Info => "Failed to get agent info",
        Phase::Run => "Agent execution error",
    };
    let reason = &why.reason;
    let told = format!("Agentic search failed - {what} - Agent ID: [{agent}], Error: [{reason}]");
    IndexError::illegal_argument(told).with_caused_by(why)
}

impl Translator {
    /// What the agent is asked.
    fn asked(&self, question: Agentic, state: &State) -> Value {
        let mut asked = json!({"question": question.text});
        if let Some(memory) = question.memory {
            asked["memory_id"] = memory.into();
        }
        if !state.indices.is_empty() {
            asked["indices"] = json!(state.indices);
        }
        if !question.fields.is_empty() {
            asked["query_fields"] = json!(question.fields).to_string().into();
        }
        if let Some(model) = &self.embedding {
            asked["embedding_model_id"] = model.as_str().into();
        }
        asked
    }
}

impl Step for Translator {
    fn run(&self, body: &mut Map<String, Value>, state: &mut State) -> Result<(), IndexError> {
        let Some(question) = question(body)? else {
            return Ok(());
        };
        let agent = &self.agent;
        let others = OTHERS.iter().filter_map(|name| body.get(*name));
        if others.into_iter().any(is_asked) {
            return Err(IndexError::illegal_argument(format!(
                "Agentic search blocked - Invalid usage with other search features like aggregation, sort, filters, collapse - Agent ID: [{agent}]"
            )));
        }
        let asked = self.asked(question, state).to_string();
        let said = state.models.answers(agent, Wish::Query, &[&asked], 1);
        let Some(said) = said?.and_then(|said| said.into_iter().next()) else {
            return Ok(());
        };
        let written = Written::read(&said);
        let query = whole_numbers(&written.query);
        let length = query.encode_utf16().count();
        if length > LONGEST_QUERY {
            let why = format!(
                "Agentic search blocked - Response size exceeded limit - Agent ID: [{agent}], Size: [{length}]. Maximum allowed size is {LONGEST_QUERY} characters."
            );
            return Err(failed(agent, Phase::Run, IndexError::illegal_argument(why)));
        }
        let mut search: Map<String, Value> = serde_json::from_str(&query).map_err(|err| {
            let why = format!(
                "Agentic search failed - Parse error - Agent ID: [{agent}], Error: [{err}]"
            );
            IndexError::of(ErrorKind::IoException, why)
        })?;
        let read = request::body(query.as_bytes());
        let read = read.and_then(|node| request::search(node.as_ref(), None, None));
        read.map_err(|error| failed(agent, Phase::Run, error))?;
        for kept in ["ext", "_source", "verbose_pipeline", "search_pipeline"] {
            if let Some(value) = body.get(kept) {
                search.insert(kept.to_owned(), value.clone());
            }
        }
        *body = search;
        state.index.clone_from(&written.index);
        state.written = Some(Written { query, ..written });
        Ok(())
    }

    fn asks_model(&self) -> bool {
        true
    }

    /// Without the query of the agent there is nothing to search for.
    fn is_needed(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
