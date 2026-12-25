//! The full-text queries as parsed from the body (spec §5 M8, ADR 0011): `match` and `match_phrase` and their
//! parameters. What they mean for a field is decided per shard (`text`).
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/>

use serde_json::Value;

use super::{
    fuzzy, params,
    query::{Query, boost, float, single_field, unsupported},
    refused::Refused,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

/// How the terms of an analyzed query combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Operator {
    #[default]
    Or,
    And,
}

/// A `match` query, or a `match_bool_prefix` one, which differs in its last word.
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
    /// How each word finds the terms near it; `None` finds the word itself.
    pub fuzzy: Option<fuzzy::Options>,
    /// `match_bool_prefix`: the last word is the start of a term.
    pub last_is_prefix: bool,
    /// `auto_generate_synonyms_phrase_query`: the words of a synonym of several must stand side by side.
    pub long_synonyms: LongSynonyms,
    pub boost: f32,
}

impl Match {
    /// `query` on `field`, with the defaults of a `match`.
    #[must_use]
    pub fn new(field: &str, query: Value) -> Self {
        Self {
            field: field.to_owned(),
            query,
            operator: Operator::Or,
            minimum_should_match: None,
            analyzer: None,
            zero_terms_all: false,
            lenient: false,
            fuzzy: None,
            last_is_prefix: false,
            long_synonyms: LongSynonyms::Phrases,
            boost: 1.0,
        }
    }

    /// The query's name in the request.
    #[must_use]
    pub fn name(&self) -> &'static str {
        if self.last_is_prefix {
            "match_bool_prefix"
        } else {
            "match"
        }
    }
}

/// Parses `{"match": {"field": "text"}}` or `{"match": {"field": {"query": "text", ...}}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a missing query text, `illegal_argument_exception`
/// for an unknown operator or a fuzzy parameter that is out of range.
pub fn match_query(body: &Node) -> Result<Query, IndexError> {
    let (parsed, bad_rewrite) = match_params(body, false)?;
    if parsed.query.is_null() {
        return Err(IndexError::parsing(
            "No text specified for text query",
            body.end,
        ));
    }
    Ok(unless_refused(parsed, bad_rewrite))
}

/// Parses `{"match_bool_prefix": {"field": "text"}}` and its long form.
/// <https://docs.opensearch.org/3.10/query-dsl/full-text/match-bool-prefix/>
///
/// # Errors
///
/// As [`match_query`], and `illegal_argument_exception` for a missing field or query text.
pub fn match_bool_prefix(body: &Node) -> Result<Query, IndexError> {
    if body.fields().is_some_and(<[Field]>::is_empty) {
        return Err(IndexError::illegal_argument(
            "[match_bool_prefix] requires fieldName",
        ));
    }
    let (parsed, bad_rewrite) = match_params(body, true)?;
    if parsed.query.is_null() {
        return Err(IndexError::illegal_argument(
            "[match_bool_prefix] requires query value",
        ));
    }
    Ok(unless_refused(parsed, bad_rewrite))
}

/// `query`, unless its `fuzzy_rewrite` is no method.
fn unless_refused(query: Match, bad_rewrite: Option<String>) -> Query {
    match bad_rewrite {
        Some(reason) => Refused::query(None, reason),
        None => Query::Match(query),
    }
}

/// The field and parameters of a `match`, or of a `match_bool_prefix` when `last_is_prefix`, and why its `fuzzy_rewrite` is
/// no method.
fn match_params(body: &Node, last_is_prefix: bool) -> Result<(Match, Option<String>), IndexError> {
    let mut parsed = Match::new("", Value::Null);
    parsed.last_is_prefix = last_is_prefix;
    let name = parsed.name();
    let field = one_field(name, body)?;
    parsed.field.clone_from(&field.name);
    let Some(params) = field.value.fields() else {
        parsed.query = short(&field.value)?;
        return Ok((parsed, None));
    };
    let mut fuzzy = fuzzy::Params::default();
    for param in params {
        let value = scalar(name, param)?;
        match param.name.as_str() {
            "query" => parsed.query = value.to_value(),
            "operator" => parsed.operator = operator(value)?,
            "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
            "analyzer" => parsed.analyzer = Some(text(value)),
            "boost" => parsed.boost = boost(name, value)?,
            "_name" => {}
            _ if fuzzy.set(name, param)? => {}
            _ if last_is_prefix => return Err(unsupported(name, param)),
            "zero_terms_query" => parsed.zero_terms_all = zero_terms(value)?,
            "lenient" => parsed.lenient = flag(value)?,
            "auto_generate_synonyms_phrase_query" => parsed.long_synonyms = long_synonyms(value)?,
            "cutoff_frequency" => drop(float(name, param)?),
            _ => return Err(unsupported(name, param)),
        }
    }
    let bad_rewrite = fuzzy.refused();
    parsed.fuzzy = fuzzy.finish(name)?;
    Ok((parsed, bad_rewrite))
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
                let value = scalar("match_phrase", param)?;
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
        None => parsed.query = short(&field.value)?,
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
pub(super) fn one_field<'a>(query: &str, body: &'a Node) -> Result<&'a Field, IndexError> {
    if let Some([Field { value, .. }, _, ..]) = body.fields()
        && let Kind::Array(_) = value.kind
        && query != "fuzzy"
    {
        // A list is refused before a second field.
        params::text(value)?;
    }
    if let Some([first, second, ..]) = body.fields() {
        return Err(IndexError::parsing(
            format!(
                "[{query}] query doesn't support multiple fields, found [{}] and [{}]",
                first.name, second.name
            ),
            second.value.pos,
        ));
    }
    if body.fields().is_some_and(<[Field]>::is_empty) {
        return Err(match query {
            "match" => IndexError::parsing("No text specified for text query", body.end),
            "match_phrase" | "match_phrase_prefix" | "match_bool_prefix" => {
                IndexError::illegal_argument(format!("[{query}] requires fieldName"))
            }
            "fuzzy" => IndexError::illegal_argument("field name cannot be null or empty"),
            _ => IndexError::illegal_argument("field name is null or empty"),
        });
    }
    single_field(query, body)
}

/// The value of a field that stands for the whole query on it, which is no list; `null` for none.
pub(super) fn short(node: &Node) -> Result<Value, IndexError> {
    if node.kind != Kind::Null {
        params::text(node)?;
    }
    Ok(node.to_value())
}

/// A parameter's value, which OpenSearch's full-text parsers refuse to be `null`.
pub(super) fn no_null<'a>(query: &str, param: &'a Field) -> Result<&'a Node, IndexError> {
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

/// As [`no_null`], for a parser that takes no list or object either.
pub(super) fn scalar<'a>(query: &str, param: &'a Field) -> Result<&'a Node, IndexError> {
    if matches!(param.value.kind, Kind::Array(_) | Kind::Object(_)) {
        return Err(IndexError::parsing(
            format!(
                "[{query}] unknown token [{}] after [{}]",
                param.value.token(),
                param.name
            ),
            param.value.pos,
        ));
    }
    no_null(query, param)
}

/// A `slop` of `query`, never negative.
pub(super) fn slop(query: &str, node: &Node) -> Result<u32, IndexError> {
    let slop = whole(query, "slop", node)?;
    if slop < 0 {
        return Err(IndexError::illegal_argument("No negative slop allowed."));
    }
    Ok(u32::try_from(slop).unwrap_or(u32::MAX))
}

/// The parameter `name` of `query`: a whole number, or a string or fraction read as one (Java's `intValue`).
pub(super) fn whole(query: &str, name: &str, node: &Node) -> Result<i64, IndexError> {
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
            format!(
                "[{query}] [{name}] must be a number, found [{}]",
                text(node)
            ),
            node.pos,
        ));
    };
    // Truncated toward zero, as Java's `(int)`; `as` would saturate the same way but is a lossy cast.
    Ok(format!("{:.0}", number.trunc()).parse().unwrap_or(i64::MAX))
}

/// A parameter's text, as Java's `toString` gives it.
pub(super) fn text(node: &Node) -> String {
    match node.to_value() {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

/// What a synonym of several words, such as `new york`, asks of them (`auto_generate_synonyms_phrase_query`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LongSynonyms {
    /// To stand side by side.
    Phrases,
    /// To be there.
    Words,
}

pub(super) fn long_synonyms(node: &Node) -> Result<LongSynonyms, IndexError> {
    Ok(if flag(node)? {
        LongSynonyms::Phrases
    } else {
        LongSynonyms::Words
    })
}

/// `true` or `false`, as a boolean or a string; an empty string is `false`.
pub(super) fn flag(node: &Node) -> Result<bool, IndexError> {
    match text(node).as_str() {
        "true" => Ok(true),
        "false" | "" => Ok(false),
        other => Err(params::not_a_flag(other)),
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
