//! `query_string` (spec §5 M10): Lucene's query syntax in one string, and the URL's `q=` on `_search` and `_count`.
//! The string is parsed on each shard, as OpenSearch parses it, into the queries Edgewit already has: `match` and
//! `multi_match` for terms and phrases, `wildcard` for patterns, `range`, `exists` and `bool`.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use super::{
    aliased,
    compile::{Context, compile, shard_error},
    full_text::{LongSynonyms, flag, no_null, text},
    fuzzy, given, limits,
    multi_match::{self, Type},
    outside,
    query::{Query, boost, object, unsupported},
    refused::{Refused, Why},
    rewrite::Method,
    simple_query_string::{flags::Flags, syntax as simple},
    uncreated,
};
use crate::{
    aggs::zone::Zone,
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node as JsonNode},
    mapping::Mappings,
};

pub mod ast;
mod comparison;
mod exists;
mod expand;
mod gone;
pub mod size;
pub mod syntax;

use expand::Expander;
use gone::Gone;
use syntax::{IsGone, Node, Occur, Operator};

/// Why a pattern cannot start with a wildcard when `allow_leading_wildcard` is `false`.
const LEADING_WILDCARD: &str = "'*' or '?' not allowed as first character in WildcardQuery";

/// A `query_string` query.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryString {
    pub query: String,
    /// `default_field` or `fields`, with boosts; empty for every field (`*`).
    pub fields: Vec<(String, f32)>,
    /// Whether they are listed in `fields`: OpenSearch does not read their words, only their ranges, in `time_zone`.
    pub listed: bool,
    pub default_operator: Operator,
    pub analyzer: Option<String>,
    /// What holds for the phrases in the string alone.
    pub quoted: Box<Quoted>,
    pub lenient: Option<bool>,
    pub allow_leading_wildcard: bool,
    pub minimum_should_match: Option<String>,
    pub tie_breaker: Option<f32>,
    pub phrase_slop: u32,
    /// `auto_generate_synonyms_phrase_query`: the words of a synonym of several must stand side by side.
    pub long_synonyms: LongSynonyms,
    /// `fuzziness` and the `fuzzy_*` parameters, for `term~`.
    pub fuzzy: fuzzy::Options,
    /// How the terms that a pattern finds are scored.
    pub rewrite: Option<Method>,
    pub boost: f32,
    /// How its operators are read if it is a `simple_query_string`, whose fields each add to the score of a word.
    pub simple: Option<Flags>,
    /// Of its dates without an offset.
    pub zone: Option<Zone>,
    /// How the fields of a text are searched and combined.
    pub kind: Type,
}

/// What holds for the phrases of a query alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Quoted {
    /// Their analyzer, in place of the query's.
    pub analyzer: Option<String>,
    /// The ending of the fields that they are searched in, where there are such.
    pub field_suffix: Option<String>,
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
            listed: false,
            default_operator: operator,
            analyzer: None,
            quoted: Box::default(),
            lenient: None,
            allow_leading_wildcard: true,
            minimum_should_match: None,
            tie_breaker: None,
            phrase_slop: 0,
            long_synonyms: LongSynonyms::Phrases,
            fuzzy: fuzzy::Options::default(),
            rewrite: None,
            boost: 1.0,
            simple: None,
            zone: None,
            kind: Type::BestFields,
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
        self.tie_breaker.unwrap_or(self.kind.tie_breaker())
    }
}

/// Parses `{"query_string": {"query": "...", ...}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing query or an unknown parameter.
pub fn parse(body: &JsonNode) -> Result<Query, IndexError> {
    let mut parsed = QueryString::from_url("", None, Operator::Or);
    let (mut query, mut is_escaped) = (None, false);
    let (mut rewrite, mut fuzzy_rewrite, mut default_field) = (None, None, None);
    for param in object("query_string", body)? {
        let value = no_null("query_string", param)?;
        match param.name.as_str() {
            "query" => query = Some(only_text("query_string", param)?),
            "default_field" => default_field = Some(text(value)),
            "fields" => {
                parsed.fields = multi_match::field_list("query_string", value)?;
                parsed.listed = true;
            }
            "default_operator" => {
                parsed.default_operator =
                    operator(&text(value)).map_err(|error| error.read_at(value.pos))?;
            }
            "analyzer" => parsed.analyzer = Some(text(value)),
            "quote_analyzer" => parsed.quoted.analyzer = Some(text(value)),
            "lenient" => parsed.lenient = Some(flag(value)?),
            "allow_leading_wildcard" => {
                parsed.allow_leading_wildcard = flag(value)?;
            }
            "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
            "type" => parsed.kind = multi_match::kind(value)?,
            "tie_breaker" => parsed.tie_breaker = Some(given::float(value)?),
            "phrase_slop" => parsed.phrase_slop = super::full_text::slop("query_string", value)?,
            "auto_generate_synonyms_phrase_query" => {
                parsed.long_synonyms = super::full_text::long_synonyms(value)?;
            }
            "boost" => parsed.boost = boost("query_string", value)?,
            "fuzziness"
            | "fuzzy_max_expansions"
            | "fuzzy_prefix_length"
            | "fuzzy_transpositions" => {
                let name = param.name.trim_start_matches("fuzzy_");
                parsed.fuzzy.set("query_string", name, value)?;
            }
            "analyze_wildcard" | "enable_position_increments" => drop(flag(value)?),
            "max_determinized_states" => most_states(value)?,
            "quote_field_suffix" => {
                parsed.quoted.field_suffix = Some(only_text("query_string", param)?);
            }
            "_name" => {}
            "rewrite" => rewrite = Some(Method::parse(&text(value))),
            "fuzzy_rewrite" => fuzzy_rewrite = Some(Method::parse(&text(value))),
            "escape" => is_escaped = flag(value)?,
            "time_zone" => parsed.zone = Some(Zone::parsed(&text(value))?),
            _ => return Err(unsupported("query_string", param)),
        }
    }
    let Some(query) = query else {
        return Err(IndexError::parsing(
            "[query_string] must be provided with a [query]",
            body.end,
        ));
    };
    if let Some(field) = default_field {
        if !parsed.fields.is_empty() {
            return Ok(Refused::because(Why::Fields));
        }
        parsed.fields = vec![(field, 1.0)];
    }
    parsed.query = if is_escaped { escaped(&query) } else { query };
    match (fuzzy_rewrite.transpose(), rewrite.transpose()) {
        (Ok(fuzzy), Ok(rewrite)) => {
            parsed.fuzzy.rewrite = fuzzy;
            parsed.rewrite = rewrite;
        }
        (Err(reason), _) | (_, Err(reason)) => return Ok(Refused::query(None, reason)),
    }
    if let Some(reason) = multi_match::too_high(parsed.tie_breaker) {
        return Ok(Refused::query(None, reason));
    }
    Ok(Query::QueryString(parsed))
}

/// The text to search for, no list and no object.
pub(super) fn only_text(query: &str, param: &Field) -> Result<String, IndexError> {
    if let Kind::Array(_) | Kind::Object(_) = param.value.kind {
        return Err(unsupported(query, param));
    }
    Ok(text(&param.value))
}

/// `text` without the syntax in it, as Lucene's `QueryParserBase.escape` writes it.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for char in text.chars() {
        if "\\+-!():^[]\"{}~*?|&/".contains(char) {
            out.push('\\');
        }
        out.push(char);
    }
    out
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

/// The clauses of the string of the query, without those that the analyzers leave no words of.
///
/// # Errors
///
/// Why it does not parse; a `simple_query_string` always does, but for clauses that nest too deep.
fn clauses(expander: &Expander<'_>) -> Result<Vec<(Occur, Node)>, String> {
    let query = expander.query;
    let gone = Gone::new(expander);
    let is_gone: IsGone<'_> = &|field, node| gone.is_gone(field, node);
    let Some(flags) = query.simple else {
        size::check(&query.query)?;
        return syntax::parse(&query.query, query.default_operator, is_gone);
    };
    let read = simple::parse(&query.query, query.default_operator, flags, is_gone);
    read.map_err(|_| {
        format!(
            "[simple_query_string] query text nests parentheses deeper than the limit of [{}]",
            simple::MAX_DEPTH
        )
    })
}

/// A query that finds nothing.
pub(super) fn nothing() -> Query {
    Query::Ids {
        values: Vec::new(),
        boost: 1.0,
    }
}

/// The query `query` stands for on this shard.
///
/// # Errors
///
/// `query_shard_exception` when the string does not parse, or a leading wildcard is not allowed.
pub fn expand(ctx: &Context<'_>, query: &QueryString) -> Result<Query, IndexError> {
    let mut expanded = expand_inside(ctx, query)?;
    if ctx.nesting.is_on_documents() && ctx.mappings.has_nested() {
        outside::mark(&mut expanded, ctx.mappings);
    }
    Ok(expanded)
}

/// The error for the text of a `query_string` that cannot be read. OpenSearch gives its parser's reason as the cause:
/// Edgewit gives it where the words are the same, and adds the reasons for its own refusals.
fn unparsed(ctx: &Context<'_>, text: &str, why: String) -> IndexError {
    let reason = format!("Failed to parse query [{text}]");
    if why.contains("by Edgewit") {
        return shard_error(ctx, format!("{reason}: {why}"));
    }
    let error = shard_error(ctx, reason);
    if size::is_reason(&why) {
        return error.with_caused_by(IndexError::parse(why));
    }
    if why != LEADING_WILDCARD {
        return error;
    }
    let syntax = |why: String| IndexError::of(ErrorKind::SyntaxException, why);
    let cause = syntax(format!("Cannot parse '{text}': {why}")).with_caused_by(syntax(why));
    error.with_caused_by(cause)
}

/// [`expand`] for what the objects of `nested` fields may match.
///
/// # Errors
///
/// Those of [`expand`].
pub fn expand_inside(ctx: &Context<'_>, query: &QueryString) -> Result<Query, IndexError> {
    let lenient;
    let query = if ctx.rules.lenient && query.lenient.is_none() && query.simple.is_none() {
        lenient = QueryString {
            lenient: Some(true),
            ..query.clone()
        };
        &lenient
    } else {
        query
    };
    let failed = |why: String| unparsed(ctx, &query.query, why);
    let kind = if query.simple.is_some() {
        "simple_query_string"
    } else {
        "query_string"
    };
    for (param, name) in [
        ("analyzer", &query.analyzer),
        ("quote_analyzer", &query.quoted.analyzer),
    ] {
        if let Some(name) = name {
            super::text::named_analyzer(ctx, kind, param, name)?;
        }
    }
    let expander = Expander {
        mappings: ctx.mappings,
        query,
        runs: &|query| compile(query, ctx).is_ok(),
    };
    let clauses = clauses(&expander).map_err(|why| match query.simple {
        Some(_) => uncreated::refused(ctx, why),
        None => failed(why),
    })?;
    let widest = ast::widest(&clauses);
    if query.simple.is_some() {
        limits::check_clauses(ctx, widest)?;
    } else if limits::too_many(widest) {
        return Err(failed("too many boolean clauses".to_owned()));
    }
    if clauses.is_empty() {
        return Ok(nothing());
    }
    for regex in ast::regexes(&clauses) {
        limits::check_regex(ctx, regex, "[query_string]")?;
    }
    let mut top = expander
        .group(&clauses, None, query.boost)
        .map_err(failed)?;
    if let (Some(minimum), Query::Bool(bool_query)) = (&query.minimum_should_match, &mut top) {
        bool_query.minimum_should_match = Some(minimum.clone());
    }
    aliased::rename(&mut top, ctx.mappings, Some(ctx.names));
    Ok(top)
}

/// The query `query` stands for on an index with `mappings`, for what it looks for: a lenient query keeps the fields
/// that cannot hold its text. `None` when the string does not parse.
#[must_use]
pub fn outline(mappings: &Mappings, query: &QueryString) -> Option<Query> {
    let expander = Expander {
        mappings,
        query,
        runs: &|_| true,
    };
    let clauses = clauses(&expander).ok()?;
    let mut outline = expander.group(&clauses, None, 1.0).ok()?;
    aliased::rename(&mut outline, mappings, None);
    Some(outline)
}

/// Checks `max_determinized_states`, which Edgewit needs no limit for.
fn most_states(node: &JsonNode) -> Result<(), IndexError> {
    let most = given::int(node)?;
    if most < 0 {
        return Err(IndexError::illegal_argument(format!(
            "[query_string] max_determinized_states cannot be negative but was [{most}]"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
