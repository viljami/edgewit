//! `simple_query_string` (OpenSearch Dashboards' saved-object search): the simple syntax (`+` and, `|` or, `-` not,
//! `"phrase"~2`, `prefix*`, `fuzzy~1`, parentheses), which never fails on its input. It parses into the clauses that
//! `query_string` has too, and runs as those do.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/simple-query-string/>

use super::{
    full_text::{flag, long_synonyms, no_null, text},
    multi_match,
    query::{Query, boost, object},
    query_string::{QueryString, only_text, operator},
};
use crate::{error::IndexError, json_tree::Node};

pub mod flags;
pub mod syntax;

use flags::Flags;

/// Parses `{"simple_query_string": {"query": "...", ...}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing query or an unknown parameter.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut parsed = QueryString::from_url("", None, operator("or")?);
    let (mut query, mut flags) = (None, Flags::ALL);
    for param in object("simple_query_string", body)? {
        let value = no_null("simple_query_string", param)?;
        match param.name.as_str() {
            "query" => query = Some(only_text("simple_query_string", param)?),
            "fields" => parsed.fields = multi_match::field_list("simple_query_string", value)?,
            "default_operator" => {
                parsed.default_operator =
                    operator(&text(value)).map_err(|error| error.read_at(value.pos))?;
            }
            "analyzer" => parsed.analyzer = Some(text(value)),
            "lenient" => parsed.lenient = Some(flag(value)?),
            "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
            "boost" => parsed.boost = boost("simple_query_string", value)?,
            "flags" => flags = Flags::parse(value)?,
            "fuzzy_max_expansions" | "fuzzy_prefix_length" | "fuzzy_transpositions" => {
                let name = param.name.trim_start_matches("fuzzy_");
                parsed.fuzzy.set("simple_query_string", name, value)?;
            }
            "auto_generate_synonyms_phrase_query" => parsed.long_synonyms = long_synonyms(value)?,
            "analyze_wildcard" => drop(flag(value)?),
            "quote_field_suffix" => {
                parsed.quoted.field_suffix = Some(only_text("simple_query_string", param)?);
            }
            "_name" => {}
            name => {
                return Err(IndexError::parsing(
                    format!("[simple_query_string] unsupported field [{name}]"),
                    value.pos,
                ));
            }
        }
    }
    let Some(query) = query else {
        return Err(IndexError::parsing(
            "[simple_query_string] query text missing",
            body.end,
        ));
    };
    parsed.query = query;
    parsed.kind = multi_match::Type::MostFields;
    parsed.simple = Some(flags);
    Ok(Query::QueryString(parsed))
}

#[cfg(test)]
mod tests;
