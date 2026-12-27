//! What a document-level monitor looks for: queries that each new document of its indices is held against (ADR 0309).

pub mod finding;
pub mod position;

use serde_json::{Value, json};

use crate::{
    Refusal,
    condition::{Condition, Part, without_spaces},
    fields::{Fields, flag, list, needed, text},
};

/// The first release with these monitors.
pub const SINCE: (u64, u64) = (23, 5);

/// The most queries of a monitor: one search asks them all.
const MAX_QUERIES: usize = 1000;

/// The longest name of a query, in characters, as in OpenSearch.
const LONGEST_NAME: usize = 256;

/// What a tag cannot have, as conditions could not name it.
const BREAKS_TAGS: &[char] = &[' ', '[', ']', '{', '}', '(', ')'];

/// The input `doc_level_input`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Documents {
    description: String,
    pub indices: Vec<String>,
    pub queries: Vec<Query>,
    /// Whether the nodes of OpenSearch share the work. Shown as it was given: Edgewit's searches always do.
    fan_out: bool,
}

/// One of its queries, in the syntax of `query_string`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub id: String,
    pub name: String,
    /// The fields of words that name none; every field without them.
    fields: Vec<String>,
    asked: String,
    pub tags: Vec<String>,
    /// Shown as they were given: they spare OpenSearch the other fields of a document.
    field_names: Vec<String>,
}

impl Documents {
    /// The input in a request; `make_id` gives an id to queries without one.
    ///
    /// # Errors
    ///
    /// A field is missing, or cannot be used.
    pub fn parse(input: &Fields, make_id: &mut dyn FnMut() -> String) -> Result<Self, Refusal> {
        let indices = names(input, "indices")?;
        if indices.is_empty() {
            return Err(Refusal::bad("DocLevelMonitorInput has no indices"));
        }
        let queries = list(input, "queries")?;
        if queries.len() > MAX_QUERIES {
            return Err(Refusal::bad(format!(
                "A doc_level_monitor has at most {MAX_QUERIES} queries in Edgewit"
            )));
        }
        let queries = queries.iter().map(|query| {
            let query = crate::fields::object(query, "queries")?;
            Query::parse(query, make_id)
        });
        Ok(Self {
            description: text(input, "description")?.unwrap_or_default(),
            indices,
            queries: queries.collect::<Result<_, _>>()?,
            fan_out: flag(input, "fan_out_enabled")?.unwrap_or(true),
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let queries: Vec<Value> = self.queries.iter().map(Query::render).collect();
        json!({"doc_level_input": {
            "description": self.description,
            "indices": self.indices,
            "queries": queries,
            "fan_out_enabled": self.fan_out,
        }})
    }

    /// The query that finds documents which match one of the queries. A hit names those by their places in
    /// `matched_queries`.
    #[must_use]
    pub fn query(&self) -> Value {
        let queries = self.queries.iter().zip(0_usize..);
        let queries: Vec<Value> = queries
            .map(|(query, at)| {
                let mut asked = json!({"query": query.asked, "_name": at.to_string()});
                if !query.fields.is_empty() {
                    asked["fields"] = json!(query.fields);
                }
                json!({"query_string": asked})
            })
            .collect();
        json!({"bool": {"should": queries, "minimum_should_match": 1}})
    }
}

/// Whether `condition` holds for a document that matches `queries`.
#[must_use]
pub fn meets(condition: &Condition, queries: &[&Query]) -> bool {
    condition.holds(&|part, asked| {
        queries.iter().any(|query| {
            let is_it = |text: &String| without_spaces(text) == asked;
            match part {
                Part::Id => is_it(&query.id),
                Part::Name => is_it(&query.name),
                Part::Tag => query.tags.iter().any(is_it),
            }
        })
    })
}

impl Query {
    fn parse(query: &Fields, make_id: &mut dyn FnMut() -> String) -> Result<Self, Refusal> {
        let name = needed(query, "name")?;
        if name.is_empty() || name.chars().count() > LONGEST_NAME {
            return Err(Refusal::bad(format!(
                "The query name, {name}, should be between 1 - {LONGEST_NAME} characters."
            )));
        }
        let tags = names(query, "tags")?;
        if let Some(tag) = tags.iter().find(|tag| tag.contains(BREAKS_TAGS)) {
            return Err(Refusal::bad(format!(
                "The query tag, {tag}, contains an invalid character: [' ','[',']','{{','}}','(',')']"
            )));
        }
        let written = needed(query, "query")?;
        if written.trim().is_empty() {
            return Err(Refusal::bad(format!(
                "The query [{name}] is empty: it would find nothing"
            )));
        }
        Ok(Self {
            id: text(query, "id")?
                .filter(|id| !id.is_empty())
                .unwrap_or_else(make_id),
            name,
            fields: names(query, "fields")?,
            asked: written,
            tags,
            field_names: names(query, "query_field_names")?,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "fields": self.fields,
            "query": self.asked,
            "tags": self.tags,
            "query_field_names": self.field_names,
        })
    }
}

/// The texts of the list `name`.
fn names(fields: &Fields, name: &str) -> Result<Vec<String>, Refusal> {
    let texts = list(fields, name)?.iter().map(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Refusal::bad(format!("[{name}] must be a list of texts")))
    });
    texts.collect()
}

#[cfg(test)]
mod tests;
