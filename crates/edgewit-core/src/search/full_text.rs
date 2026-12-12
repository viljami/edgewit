//! The full-text queries as parsed from the body (spec §5 M8, ADR 0011): `match` and its parameters. What they mean
//! for a field is decided per shard (`text`).
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/>

use serde_json::Value;

use super::query::{Query, boost, single_field, unsupported};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// How the terms of an analyzed query combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Operator {
    #[default]
    Or,
    And,
}

/// A `match` query.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub field: String,
    /// The query text, or a number or boolean for a non-text field.
    pub query: Value,
    pub operator: Operator,
    /// As given: a count (`2`, `-1`) or a percentage (`"50%"`).
    pub minimum_should_match: Option<String>,
    /// Overrides the field's search analyzer.
    pub analyzer: Option<String>,
    /// `zero_terms_query: all`: a query that analyzes to no terms matches every document.
    pub zero_terms_all: bool,
    /// Values a field cannot hold match nothing instead of failing.
    pub lenient: bool,
    pub boost: f32,
}

/// Parses `{"match": {"field": "text"}}` or `{"match": {"field": {"query": "text", ...}}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a missing query text, `illegal_argument_exception`
/// for an unknown operator; Edgewit's own `parsing_exception` for `fuzziness`, which it does not support.
pub fn match_query(body: &Node) -> Result<Query, IndexError> {
    // OpenSearch's match parser reads the second field's value before refusing it, so it reports that position.
    if let Some([first, second, ..]) = body.fields() {
        return Err(IndexError::parsing(
            format!(
                "[match] query doesn't support multiple fields, found [{}] and [{}]",
                first.name, second.name
            ),
            second.value.pos,
        ));
    }
    let field = single_field("match", body)?;
    let mut parsed = Match {
        field: field.name.clone(),
        query: Value::Null,
        operator: Operator::Or,
        minimum_should_match: None,
        analyzer: None,
        zero_terms_all: false,
        lenient: false,
        boost: 1.0,
    };
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let value = &param.value;
                match param.name.as_str() {
                    "query" => parsed.query = value.to_value(),
                    "operator" => parsed.operator = operator(value)?,
                    "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
                    "analyzer" => parsed.analyzer = Some(text(value)),
                    "zero_terms_query" => parsed.zero_terms_all = zero_terms(value)?,
                    "lenient" => parsed.lenient = value.to_value() == Value::Bool(true),
                    "boost" => parsed.boost = boost("match", value)?,
                    "fuzziness" => {
                        return Err(IndexError::parsing(
                            "[match] query parameter [fuzziness] is not supported by Edgewit",
                            value.pos,
                        ));
                    }
                    "_name"
                    | "prefix_length"
                    | "max_expansions"
                    | "fuzzy_transpositions"
                    | "fuzzy_rewrite"
                    | "auto_generate_synonyms_phrase_query"
                    | "cutoff_frequency" => {}
                    _ => return Err(unsupported("match", param)),
                }
            }
        }
        None => parsed.query = field.value.to_value(),
    }
    if parsed.query.is_null() {
        return Err(IndexError::parsing(
            "No text specified for text query",
            body.end,
        ));
    }
    Ok(Query::Match(parsed))
}

/// A parameter's text, as Java's `toString` gives it.
fn text(node: &Node) -> String {
    match node.to_value() {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

fn operator(node: &Node) -> Result<Operator, IndexError> {
    let name = text(node);
    match name.to_ascii_lowercase().as_str() {
        "or" => Ok(Operator::Or),
        "and" => Ok(Operator::And),
        _ => Err(IndexError::illegal_argument(format!(
            "No enum constant org.opensearch.index.query.Operator.{}",
            name.to_ascii_uppercase()
        ))),
    }
}

fn zero_terms(node: &Node) -> Result<bool, IndexError> {
    match &node.kind {
        Kind::String(name) if name.eq_ignore_ascii_case("all") => Ok(true),
        Kind::String(name) if name.eq_ignore_ascii_case("none") => Ok(false),
        _ => Err(IndexError::parsing(
            format!("Unsupported zero_terms_query value [{}]", text(node)),
            node.pos,
        )),
    }
}

#[cfg(test)]
mod tests;
