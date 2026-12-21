//! `query_string` (spec §5 M10): Lucene's query syntax in one string, and the URL's `q=` on `_search` and `_count`.
//! The string is parsed on each shard, as OpenSearch parses it, into the queries Edgewit already has: `match` and
//! `multi_match` for terms and phrases, `wildcard` for patterns, `range`, `exists` and `bool`.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use serde_json::Value;

use super::{
    compile::{Context, shard_error},
    full_text::{Match, Operator as MatchOperator, no_null, text},
    fuzzy::{self, Fuzziness, Fuzzy},
    lucene_regex,
    multi_match::{self, MultiMatch, Type},
    query::{Bool, Query, Range, boost, object, unsupported},
    term_pattern::{Kind as PatternKind, TermPattern},
};
use crate::{error::IndexError, fields, json_tree::Node as JsonNode, mapping::FieldType};

pub mod ast;
pub mod syntax;

use syntax::{Node, Occur, Operator};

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

/// How deep the groups of `query` may nest.
#[must_use]
pub fn max_depth(query: &QueryString) -> usize {
    if query.simple {
        SIMPLE_MAX_DEPTH
    } else {
        syntax::MAX_DEPTH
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
    let max_depth = max_depth(query);
    let clauses = syntax::parse_nested(&query.query, query.default_operator, max_depth).map_err(|why| {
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
    let expander = Expander { ctx, query };
    let mut top = expander
        .group(&clauses, None, query.boost)
        .map_err(failed)?;
    if let (Some(minimum), Query::Bool(bool_query)) = (&query.minimum_should_match, &mut top) {
        bool_query.minimum_should_match = Some(minimum.clone());
    }
    Ok(top)
}

struct Expander<'a> {
    ctx: &'a Context<'a>,
    query: &'a QueryString,
}

impl Expander<'_> {
    fn fields(&self, field: Option<&str>) -> Vec<(String, f32)> {
        field.map_or_else(
            || self.query.fields.clone(),
            |field| vec![(field.to_owned(), 1.0)],
        )
    }

    fn group(
        &self,
        clauses: &[(Occur, Node)],
        field: Option<&str>,
        boost: f32,
    ) -> Result<Query, String> {
        let mut bool_query = Bool {
            boost,
            ..Bool::default()
        };
        for (occur, node) in clauses {
            let query = self.node(node, field)?;
            match occur {
                Occur::Must => bool_query.must.push(query),
                Occur::Should => bool_query.should.push(query),
                Occur::MustNot => bool_query.must_not.push(query),
            }
        }
        // A purely negative query matches everything but what it excludes, as OpenSearch makes it.
        if bool_query.must.is_empty()
            && bool_query.should.is_empty()
            && !bool_query.must_not.is_empty()
        {
            bool_query.must.push(Query::MatchAll { boost: 1.0 });
        }
        let single =
            bool_query.must_not.is_empty() && bool_query.must.len() + bool_query.should.len() == 1;
        if single && boost.to_bits() == 1.0_f32.to_bits() {
            return Ok(bool_query
                .must
                .pop()
                .or_else(|| bool_query.should.pop())
                .unwrap_or(Query::MatchAll { boost: 1.0 }));
        }
        Ok(Query::Bool(bool_query))
    }

    fn node(&self, node: &Node, inherited: Option<&str>) -> Result<Query, String> {
        Ok(match node {
            Node::All => Query::MatchAll { boost: 1.0 },
            Node::Exists { field } => Query::Exists {
                field: field.clone(),
                boost: 1.0,
            },
            Node::Group {
                field,
                clauses,
                boost,
            } => self.group(
                clauses,
                field.as_deref().or(inherited),
                boost.unwrap_or(1.0),
            )?,
            Node::Term { field, text, boost } => self.text(
                field.as_deref().or(inherited),
                text,
                Type::BestFields,
                0,
                boost.unwrap_or(1.0),
            ),
            Node::Phrase {
                field,
                text,
                slop,
                boost,
            } => self.text(
                field.as_deref().or(inherited),
                text,
                Type::Phrase,
                (*slop).max(self.query.phrase_slop),
                boost.unwrap_or(1.0),
            ),
            Node::Pattern {
                field,
                pattern,
                boost,
            } => self.pattern(
                field.as_deref().or(inherited),
                pattern,
                boost.unwrap_or(1.0),
            )?,
            Node::Regex {
                field,
                pattern,
                boost,
            } => self.terms(
                field.as_deref().or(inherited),
                PatternKind::Regexp(lucene_regex::ALL),
                pattern,
                boost.unwrap_or(1.0),
            ),
            Node::Fuzzy {
                field,
                text,
                similarity,
                boost,
            } => self.fuzzy(
                field.as_deref().or(inherited),
                text,
                *similarity,
                boost.unwrap_or(1.0),
            ),
            Node::Range {
                field,
                lower,
                upper,
                include_lower,
                include_upper,
                boost,
            } => {
                let (lower, upper) = (
                    lower.clone().map(Value::String),
                    upper.clone().map(Value::String),
                );
                let ranges = self
                    .concrete(field.as_deref().or(inherited), |kind| {
                        !matches!(kind, FieldType::Text(_))
                    })
                    .into_iter()
                    .map(|name| {
                        Query::Range(Range {
                            field: name,
                            gt: lower.clone().filter(|_| !include_lower),
                            gte: lower.clone().filter(|_| *include_lower),
                            lt: upper.clone().filter(|_| !include_upper),
                            lte: upper.clone().filter(|_| *include_upper),
                            format: None,
                            boost: boost.unwrap_or(1.0),
                        })
                    })
                    .collect();
                any_of(ranges)
            }
        })
    }

    /// A term or a phrase: `match` on one field, `multi_match` on several.
    fn text(&self, field: Option<&str>, text: &str, kind: Type, slop: u32, boost: f32) -> Query {
        let fields = self.fields(field);
        let lenient = self.query.lenient;
        if let [(name, weight)] = &fields[..]
            && !name.contains('*')
            && kind == Type::BestFields
        {
            return Query::Match(Match {
                field: name.clone(),
                query: Value::String(text.to_owned()),
                operator: match self.query.default_operator {
                    Operator::Or => MatchOperator::Or,
                    Operator::And => MatchOperator::And,
                },
                minimum_should_match: None,
                analyzer: self.query.analyzer.clone(),
                zero_terms_all: false,
                lenient: lenient.unwrap_or(false),
                boost: boost * weight,
            });
        }
        Query::MultiMatch(MultiMatch {
            query: Value::String(text.to_owned()),
            fields,
            kind,
            tie_breaker: self.query.tie_breaker,
            operator: match self.query.default_operator {
                Operator::Or => MatchOperator::Or,
                Operator::And => MatchOperator::And,
            },
            minimum_should_match: None,
            analyzer: self.query.analyzer.clone(),
            slop,
            zero_terms_all: false,
            lenient,
            boost,
        })
    }

    /// A wildcard pattern on each `keyword` and `text` field it may reach; text patterns are lowercased, as the
    /// standard analyzer would normalize them.
    fn pattern(&self, field: Option<&str>, pattern: &str, boost: f32) -> Result<Query, String> {
        if !self.query.allow_leading_wildcard && pattern.starts_with(['*', '?']) {
            return Err("'*' or '?' not allowed as first character in WildcardQuery".to_owned());
        }
        Ok(self.terms(field, PatternKind::Wildcard, pattern, boost))
    }

    /// A wildcard pattern or a regular expression on each `keyword` and `text` field it may reach; on text it is
    /// lowercased, as Lucene normalizes it with the standard analyzer.
    fn terms(&self, field: Option<&str>, kind: PatternKind, pattern: &str, boost: f32) -> Query {
        let patterns = self
            .concrete(field, |kind| {
                matches!(kind, FieldType::Keyword | FieldType::Text(_))
            })
            .into_iter()
            .map(|name| {
                let text_field = matches!(
                    fields::lookup(self.ctx.mappings, &name),
                    Some(FieldType::Text(_))
                );
                Query::TermPattern(TermPattern {
                    kind,
                    value: if text_field {
                        pattern.to_lowercase()
                    } else {
                        pattern.to_owned()
                    },
                    field: name,
                    case_insensitive: false,
                    boost,
                })
            })
            .collect();
        any_of(patterns)
    }

    /// `term~` or `term~N` on each field it may reach, as one `dis_max`: within `N` edits (at most 2), or as far as
    /// `fuzziness` allows for a bare `~`. A field that is neither `keyword` nor `text` fails the query, unless it is
    /// lenient: by default only when the default fields are every field (`*`), as OpenSearch makes it.
    fn fuzzy(&self, field: Option<&str>, text: &str, similarity: Option<f32>, boost: f32) -> Query {
        let every_field = match &self.query.fields[..] {
            [] => true,
            [(name, _)] => name == "*",
            _ => false,
        };
        let mut options = self.query.fuzzy;
        if let Some(edits) = similarity {
            options.fuzziness = Fuzziness::Edits(edits);
        }
        Query::Fuzzy(Fuzzy {
            fields: self.weighted(field, |_| true),
            value: text.to_owned(),
            options,
            normalize: true,
            lenient: self.query.lenient.unwrap_or(every_field),
            tie_breaker: self.query.tie_breaker.unwrap_or(0.0),
            boost,
        })
    }

    /// The mapped fields `field` (or the default fields) reaches whose type `keep` accepts. A field named outright
    /// is kept whatever its type, so its own error shows.
    fn concrete(&self, field: Option<&str>, keep: impl Fn(&FieldType) -> bool) -> Vec<String> {
        self.weighted(field, keep)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    /// [`Self::concrete`], with each field's boost.
    fn weighted(
        &self,
        field: Option<&str>,
        keep: impl Fn(&FieldType) -> bool,
    ) -> Vec<(String, f32)> {
        let fields = self.fields(field);
        let named = fields.len() == 1 && !fields[0].0.contains('*');
        multi_match::expand(self.ctx, &fields)
            .into_iter()
            .filter(|(name, _)| named || fields::lookup(self.ctx.mappings, name).is_some_and(&keep))
            .collect()
    }
}

/// One query, or a `bool` that any of them satisfies; nothing matches when there are none.
fn any_of(mut queries: Vec<Query>) -> Query {
    match queries.len() {
        0 => Query::Ids {
            values: Vec::new(),
            boost: 1.0,
        },
        1 => queries.remove(0),
        _ => Query::Bool(Bool {
            should: queries,
            boost: 1.0,
            ..Bool::default()
        }),
    }
}

#[cfg(test)]
mod tests;
