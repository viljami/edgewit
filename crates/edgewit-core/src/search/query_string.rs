//! `query_string` (spec §5 M10): Lucene's query syntax in one string, and the URL's `q=` on `_search` and `_count`.
//! The string is parsed on each shard, as OpenSearch parses it, into the queries Edgewit already has: `match` and
//! `multi_match` for terms and phrases, `wildcard` for patterns, `range`, `exists` and `bool`.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use serde_json::Value;

use super::{
    compile::{Context, compile, shard_error},
    full_text::{no_null, text},
    fuzzy, limits, multi_match,
    query::{Query, boost, object, unsupported},
};
use crate::{error::IndexError, json_tree::Node as JsonNode, mapping::Mappings};

pub mod ast;
mod expand;
pub mod syntax;

use expand::Expander;
use syntax::{Operator, Rules};

/// A `query_string` query.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryString {
    pub query: String,
    /// `default_field` or `fields`, with boosts; empty for every field (`*`).
    pub fields: Vec<(String, f32)>,
    pub default_operator: Operator,
    pub analyzer: Option<String>,
    pub lenient: Option<bool>,
    pub allow_leading_wildcard: bool,
    pub minimum_should_match: Option<String>,
    pub tie_breaker: Option<f32>,
    pub phrase_slop: u32,
    /// `fuzziness` and the `fuzzy_*` parameters, for `term~`.
    pub fuzzy: fuzzy::Options,
    pub boost: f32,
    /// Written as a `simple_query_string`: its groups may nest 1000 deep, and a deeper one fails with its own reason.
    pub simple: bool,
}

impl QueryString {
    /// The query `q=` stands for, with `df` and `default_operator` from the URL.
    #[must_use]
    pub fn from_url(q: &str, default_field: Option<&str>, operator: Operator) -> Self {
        Self {
            query: q.to_owned(),
            fields: default_field
                .map(|field| vec![(field.to_owned(), 1.0)])
                .unwrap_or_default(),
            default_operator: operator,
            analyzer: None,
            lenient: None,
            allow_leading_wildcard: true,
            minimum_should_match: None,
            tie_breaker: None,
            phrase_slop: 0,
            fuzzy: fuzzy::Options::default(),
            boost: 1.0,
            simple: false,
        }
    }

    /// Whether a field that cannot hold the text matches nothing instead of failing the query: as given, or when the
    /// default fields are every field (`*`), as in OpenSearch. It holds for the fields the text names too (`n:abc`).
    fn is_lenient(&self) -> bool {
        self.lenient
            .unwrap_or(self.fields.is_empty() || self.fields.iter().any(|(name, _)| name == "*"))
    }

    /// How much the fields that do not score best add to a pattern's, a range's or a fuzzy term's score.
    fn tie_breaker(&self) -> f32 {
        self.tie_breaker
            .unwrap_or(if self.simple { 1.0 } else { 0.0 })
    }
}

/// Parses `{"query_string": {"query": "...", ...}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing query or an unknown parameter.
pub fn parse(body: &JsonNode) -> Result<Query, IndexError> {
    let mut parsed = QueryString::from_url("", None, Operator::Or);
    let mut query = None;
    for param in object("query_string", body)? {
        let value = no_null("query_string", param)?;
        match param.name.as_str() {
            "query" => query = Some(text(value)),
            "default_field" => parsed.fields = vec![(text(value), 1.0)],
            "fields" => parsed.fields = multi_match::field_list(value)?,
            "default_operator" => parsed.default_operator = operator(&text(value))?,
            "analyzer" => parsed.analyzer = Some(text(value)),
            "lenient" => parsed.lenient = Some(value.to_value() == Value::Bool(true)),
            "allow_leading_wildcard" => {
                parsed.allow_leading_wildcard = value.to_value() != Value::Bool(false);
            }
            "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
            "tie_breaker" => parsed.tie_breaker = text(value).parse().ok(),
            "phrase_slop" => parsed.phrase_slop = super::full_text::slop("query_string", value)?,
            "boost" => parsed.boost = boost("query_string", value)?,
            "fuzziness"
            | "fuzzy_max_expansions"
            | "fuzzy_prefix_length"
            | "fuzzy_transpositions"
            | "fuzzy_rewrite" => {
                let name = param.name.trim_start_matches("fuzzy_");
                parsed.fuzzy.set("query_string", name, value)?;
            }
            "_name"
            | "analyze_wildcard"
            | "auto_generate_synonyms_phrase_query"
            | "enable_position_increments"
            | "escape"
            | "max_determinized_states"
            | "quote_analyzer"
            | "quote_field_suffix"
            | "rewrite"
            | "time_zone"
            | "type" => {}
            _ => return Err(unsupported("query_string", param)),
        }
    }
    let Some(query) = query else {
        return Err(IndexError::parsing(
            "[query_string] must be provided with a [query]",
            body.end,
        ));
    };
    parsed.query = query;
    Ok(Query::QueryString(parsed))
}

/// `AND` or `OR`, in any case.
///
/// # Errors
///
/// `illegal_argument_exception` for anything else.
pub fn operator(name: &str) -> Result<Operator, IndexError> {
    match name.to_ascii_lowercase().as_str() {
        "or" => Ok(Operator::Or),
        "and" => Ok(Operator::And),
        _ => Err(IndexError::illegal_argument(format!(
            "No enum constant org.opensearch.index.query.Operator.{}",
            name.to_ascii_uppercase()
        ))),
    }
}

/// How deep `simple_query_string` groups may nest, as in OpenSearch.
const SIMPLE_MAX_DEPTH: usize = 1000;

/// How the string of `query` is read.
#[must_use]
fn rules(query: &QueryString) -> Rules {
    Rules {
        operator: query.default_operator,
        max_depth: if query.simple {
            SIMPLE_MAX_DEPTH
        } else {
            syntax::MAX_DEPTH
        },
        runs: !query.simple,
    }
}

/// The query `query` stands for on this shard.
///
/// # Errors
///
/// `query_shard_exception` when the string does not parse, or a leading wildcard is not allowed.
pub fn expand(ctx: &Context<'_>, query: &QueryString) -> Result<Query, IndexError> {
    // OpenSearch puts the parser's reason in a `caused_by` that Edgewit does not show, so only Edgewit's own refusals
    // add theirs to OpenSearch's reason.
    let failed = |why: String| {
        let reason = if why.contains("by Edgewit") {
            format!("Failed to parse query [{}]: {why}", query.query)
        } else {
            format!("Failed to parse query [{}]", query.query)
        };
        shard_error(ctx, reason)
    };
    let rules = rules(query);
    let max_depth = rules.max_depth;
    let clauses = syntax::parse_with(&query.query, rules).map_err(|why| {
        if query.simple && why == syntax::too_deep(max_depth, max_depth + 1) {
            shard_error(
                ctx,
                format!(
                    "failed to create query: [simple_query_string] query text nests parentheses deeper than the \
                     limit of [{max_depth}]"
                ),
            )
        } else {
            failed(why)
        }
    })?;
    let widest = ast::widest(&clauses);
    if query.simple {
        limits::check_clauses(ctx, widest)?;
    } else if limits::too_many(widest) {
        return Err(failed("too many boolean clauses".to_owned()));
    }
    for regex in ast::regexes(&clauses) {
        limits::check_regex(ctx, regex, "[query_string]")?;
    }
    let expander = Expander {
        mappings: ctx.mappings,
        query,
        runs: &|query| compile(query, ctx).is_ok(),
    };
    let mut top = expander
        .group(&clauses, None, query.boost)
        .map_err(failed)?;
    if let (Some(minimum), Query::Bool(bool_query)) = (&query.minimum_should_match, &mut top) {
        bool_query.minimum_should_match = Some(minimum.clone());
    }
    Ok(top)
}

/// The query `query` stands for on an index with `mappings`, for what it looks for: a lenient query keeps the fields
/// that cannot hold its text. `None` when the string does not parse.
#[must_use]
pub fn outline(mappings: &Mappings, query: &QueryString) -> Option<Query> {
    let clauses = syntax::parse_with(&query.query, rules(query)).ok()?;
    let expander = Expander {
        mappings,
        query,
        runs: &|_| true,
    };
    expander.group(&clauses, None, 1.0).ok()
}

#[cfg(test)]
mod tests;
