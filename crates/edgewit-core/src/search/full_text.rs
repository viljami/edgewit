//! The full-text queries as parsed from the body (spec §5 M8, ADR 0011): `match` and `match_phrase` and their
//! parameters. What they mean for a field is decided per shard (`text`).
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
    let field = one_field("match", body)?;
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
                let value = no_null("match", param)?;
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

/// A `match_phrase` query.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchPhrase {
    pub field: String,
    /// Values a field cannot hold match nothing instead of failing (`multi_match` only).
    pub lenient: bool,
    /// The query text, or a number or boolean for a non-text field.
    pub query: Value,
    /// How far apart, in moves, the terms may be: 0 for the exact phrase.
    pub slop: u32,
    /// Overrides the field's search analyzer.
    pub analyzer: Option<String>,
    /// `zero_terms_query: all`: a query that analyzes to no terms matches every document.
    pub zero_terms_all: bool,
    pub boost: f32,
}

/// Parses `{"match_phrase": {"field": "text"}}` or `{"match_phrase": {"field": {"query": "text", "slop": 1}}}`.
/// <https://docs.opensearch.org/3.10/query-dsl/full-text/match-phrase/>
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, `illegal_argument_exception` for a missing query text
/// or a negative `slop`.
pub fn match_phrase(body: &Node) -> Result<Query, IndexError> {
    let field = one_field("match_phrase", body)?;
    let mut parsed = MatchPhrase {
        field: field.name.clone(),
        lenient: false,
        query: Value::Null,
        slop: 0,
        analyzer: None,
        zero_terms_all: false,
        boost: 1.0,
    };
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let value = no_null("match_phrase", param)?;
                match param.name.as_str() {
                    "query" => parsed.query = value.to_value(),
                    "slop" => parsed.slop = slop("match_phrase", value)?,
                    "analyzer" => parsed.analyzer = Some(text(value)),
                    "zero_terms_query" => parsed.zero_terms_all = zero_terms(value)?,
                    "boost" => parsed.boost = boost("match_phrase", value)?,
                    "_name" => {}
                    _ => return Err(unsupported("match_phrase", param)),
                }
            }
        }
        None => parsed.query = field.value.to_value(),
    }
    if parsed.query.is_null() {
        return Err(IndexError::illegal_argument(
            "[match_phrase] requires query value",
        ));
    }
    Ok(Query::MatchPhrase(parsed))
}

/// The one field of a full-text query. OpenSearch's parser reads a second field's value before refusing it, so it
/// reports that value's position.
pub(super) fn one_field<'a>(
    query: &str,
    body: &'a Node,
) -> Result<&'a crate::json_tree::Field, IndexError> {
    if let Some([first, second, ..]) = body.fields() {
        return Err(IndexError::parsing(
            format!(
                "[{query}] query doesn't support multiple fields, found [{}] and [{}]",
                first.name, second.name
            ),
            second.value.pos,
        ));
    }
    single_field(query, body)
}

/// A parameter's value, which OpenSearch's full-text parsers refuse to be `null`.
pub(super) fn no_null<'a>(
    query: &str,
    param: &'a crate::json_tree::Field,
) -> Result<&'a Node, IndexError> {
    if matches!(param.value.kind, Kind::Null) {
        return Err(IndexError::parsing(
            format!(
                "[{query}] unknown token [VALUE_NULL] after [{}]",
                param.name
            ),
            param.value.pos,
        ));
    }
    Ok(&param.value)
}

/// A `slop` of `query`: a whole number, or a string or fraction read as one (Java's `intValue`), never negative.
pub(super) fn slop(query: &str, node: &Node) -> Result<u32, IndexError> {
    let number = match &node.kind {
        Kind::Number(number) => number.as_f64(),
        Kind::String(text) => Some(
            text.trim()
                .parse::<f64>()
                .map_err(|_| IndexError::number_format(text))?,
        ),
        _ => None,
    };
    let Some(number) = number else {
        return Err(IndexError::parsing(
            format!("[{query}] [slop] must be a number, found [{}]", text(node)),
            node.pos,
        ));
    };
    if number < 0.0 {
        return Err(IndexError::illegal_argument("No negative slop allowed."));
    }
    // Truncated toward zero, as Java's `(int)`; `as` would saturate the same way but is a lossy cast.
    Ok(format!("{:.0}", number.trunc()).parse().unwrap_or(u32::MAX))
}

/// A parameter's text, as Java's `toString` gives it.
pub(super) fn text(node: &Node) -> String {
    match node.to_value() {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

pub(super) fn operator(node: &Node) -> Result<Operator, IndexError> {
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

pub(super) fn zero_terms(node: &Node) -> Result<bool, IndexError> {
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
