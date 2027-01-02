//! `agentic`: a question in place of a query (ADR 0506). The processor `agentic_query_translator` of a search pipeline has an
//! agent write the query; without it there is nothing to search for.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/agentic/>

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{
    compile::Context,
    query::Query,
    refused::{Refused, Why},
    uncreated,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

/// The name of the query.
pub const NAME: &str = "agentic";

const MOST_FIELDS: usize = 25;
/// How many of Java's characters a question may have.
const LONGEST: usize = 1000;

/// What a question may not say to the model, which it is part of the prompt of.
static ORDERS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let patterns = [
        r"(?i)\b(system|instruction|prompt)\s*:",
        r"(?i)\b(execute|run|eval|script)\s*[:\(]",
    ];
    let patterns = patterns.iter().map(|pattern| Regex::new(pattern));
    patterns.filter_map(Result::ok).collect()
});

/// What an agent is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agentic {
    pub text: String,
    pub fields: Vec<String>,
    /// The conversation that the question is part of.
    pub memory: Option<String>,
}

impl Agentic {
    /// Reads `{"query_text": …, "query_fields": […], "memory_id": …}`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parsing_exception` for another field or no question, and a 400 for a question that is too long.
    pub fn read(body: &Node) -> Result<Self, IndexError> {
        let mut text = None;
        let (mut fields, mut memory) = (Vec::new(), None);
        for field in body.fields().unwrap_or_default() {
            let unknown = |field: &Field| {
                let why = format!("Unknown field [{}]", field.name);
                IndexError::parsing(why, field.value.pos)
            };
            match (&field.value.kind, field.name.as_str()) {
                // OpenSearch reads on inside it, as if its fields were those around it.
                (Kind::Object(inner), _) => {
                    let known = ["query_text", "query_fields", "memory_id"];
                    let first = inner.iter().find(|one| !known.contains(&one.name.as_str()));
                    return Err(unknown(first.unwrap_or(field)));
                }
                (Kind::Array(items), "query_fields") => {
                    if let Some(one) = items.get(MOST_FIELDS) {
                        let why = "Too many query fields. Maximum allowed is 25";
                        return Err(IndexError::parsing(why, one.pos));
                    }
                    fields = items.iter().map(Node::as_text).collect();
                }
                (Kind::Array(_), _) => return Err(unknown(field)),
                (_, "query_text") => text = Some(field.value.as_text()),
                (_, "memory_id") => memory = Some(field.value.as_text()),
                _ => return Err(unknown(field)),
            }
        }
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            return Err(IndexError::parsing("[query_text] is required", body.end));
        };
        Ok(Self {
            text: harmless(&text)?,
            fields,
            memory,
        })
    }
}

/// `text` without what could be an order to the model.
fn harmless(text: &str) -> Result<String, IndexError> {
    let mut text = text.to_owned();
    for pattern in ORDERS.iter() {
        let cut = pattern.try_replacen(&text, 0, "");
        let cut = cut.map_err(|err| IndexError::illegal_argument(err.to_string()))?;
        text = cut.into_owned();
    }
    let text = text.trim();
    if text.encode_utf16().count() > LONGEST {
        return Err(IndexError::illegal_argument(format!(
            "Query text too long. Maximum allowed length is [{LONGEST}] characters"
        )));
    }
    Ok(text.to_owned())
}

/// Parses the query, which a processor should have replaced by the time that an index is asked.
///
/// # Errors
///
/// Those of [`Agentic::read`].
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    Agentic::read(body).map(|_| Refused::because(Why::Question))
}

/// The error of an index that is asked it.
#[must_use]
pub fn unanswered(ctx: &Context<'_>) -> IndexError {
    uncreated::state(
        ctx,
        "Agentic search query must be used as top-level query, not nested inside other queries. Should be used with \
         agentic_query_translator search processor",
    )
}

#[cfg(test)]
mod tests;
