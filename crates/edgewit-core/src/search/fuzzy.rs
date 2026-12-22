//! `fuzzy` and the `term~2` of `query_string` (ADR 0080): the terms of a `keyword` or `text` field within an edit
//! distance of a term, scored as Lucene's default rewrite does: the best `max_expansions` terms by similarity, each a
//! BM25 term query boosted by its similarity, all with the largest document frequency among them.
//! <https://docs.opensearch.org/3.10/query-dsl/term/fuzzy/>

use tantivy::{
    Term,
    query::{ConstScoreQuery, EmptyQuery, TermSetQuery},
};

use super::{
    bm25::{Clause, TextQuery},
    compile::{Compiled, Context, shard_error},
    dis_max::DisMax,
    full_text::{one_field, text},
    query::{Query, boost, unsupported},
    text::{doc_freq, stats_of},
};
use crate::{error::IndexError, fields, json_tree::Node, mapping::FieldType};

mod keyword;
mod terms;

pub use terms::{Rule, edits};

/// How far a term may be: `AUTO` (by the term's length) or a number of edits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fuzziness {
    /// No edit below `low` characters, one below `high`, else two.
    Auto(u32, u32),
    Edits(f32),
}

impl Default for Fuzziness {
    fn default() -> Self {
        Self::Auto(3, 6)
    }
}

impl Fuzziness {
    /// Reads `AUTO`, `AUTO:low,high` or a number.
    ///
    /// # Errors
    ///
    /// OpenSearch's "Invalid fuzziness value: x".
    pub fn parse(text: &str) -> Result<Self, String> {
        let invalid = || format!("Invalid fuzziness value: {text}");
        let upper = text.to_uppercase();
        if let Some(rest) = upper.strip_prefix("AUTO") {
            if rest.is_empty() {
                return Ok(Self::default());
            }
            let (low, high) = rest
                .strip_prefix(':')
                .and_then(|bounds| bounds.split_once(','))
                .ok_or_else(invalid)?;
            return match (low.trim().parse(), high.trim().parse()) {
                (Ok(low), Ok(high)) => Ok(Self::Auto(low, high)),
                _ => Err(invalid()),
            };
        }
        text.trim().parse().map(Self::Edits).map_err(|_| invalid())
    }

    /// The edits allowed for `term`: at most 2, as OpenSearch's `asDistance` gives them.
    #[must_use]
    pub fn distance(self, term: &str) -> usize {
        match self {
            Self::Auto(low, high) => {
                let length = term.chars().count();
                if length < usize::try_from(low).unwrap_or(usize::MAX) {
                    0
                } else if length < usize::try_from(high).unwrap_or(usize::MAX) {
                    1
                } else {
                    2
                }
            }
            Self::Edits(edits) if edits >= 2.0 => 2,
            Self::Edits(edits) if edits >= 1.0 => 1,
            Self::Edits(_) => 0,
        }
    }
}

/// How the matching terms are scored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rewrite {
    /// Lucene's `top_terms_blended_freqs_N`, the default with `max_expansions` terms.
    #[default]
    Blended,
    /// `top_terms_blended_freqs_N`, with `N` terms.
    BlendedTop(usize),
    /// Every matching term, each document scoring the boost.
    Constant,
}

/// The options a fuzzy term is expanded with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub fuzziness: Fuzziness,
    pub prefix_length: i64,
    pub max_expansions: i64,
    pub transpositions: bool,
    pub rewrite: Rewrite,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fuzziness: Fuzziness::default(),
            prefix_length: 0,
            max_expansions: 50,
            transpositions: true,
            rewrite: Rewrite::Blended,
        }
    }
}

impl Options {
    /// Reads one of the options' parameters, named as `fuzzy` names them; `false` for any other name.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for an invalid fuzziness, and Edgewit's own for a scoring `rewrite` it does not have.
    pub fn set(&mut self, query: &str, name: &str, node: &Node) -> Result<bool, IndexError> {
        let number = || node.to_value().as_i64().or_else(|| text(node).parse().ok());
        match name {
            "fuzziness" => {
                self.fuzziness =
                    Fuzziness::parse(&text(node)).map_err(IndexError::illegal_argument)?;
            }
            "prefix_length" => self.prefix_length = number().unwrap_or(0),
            "max_expansions" => self.max_expansions = number().unwrap_or(50),
            "transpositions" => {
                self.transpositions = node.to_value() != serde_json::Value::Bool(false);
            }
            "rewrite" => self.rewrite(query, node)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Reads `rewrite` (or `fuzzy_rewrite`): the constant-score methods and `top_terms_blended_freqs_N`.
    ///
    /// # Errors
    ///
    /// Edgewit's own `parsing_exception` for the other scoring methods.
    pub fn rewrite(&mut self, query: &str, node: &Node) -> Result<(), IndexError> {
        let name = text(node);
        self.rewrite = match name.as_str() {
            "constant_score" | "constant_score_boolean" | "constant_score_blended" => {
                Rewrite::Constant
            }
            other => match other
                .strip_prefix("top_terms_blended_freqs_")
                .and_then(|size| size.parse().ok())
            {
                Some(size) => Rewrite::BlendedTop(size),
                None => {
                    return Err(IndexError::parsing(
                        format!("[{query}] query rewrite [{other}] is not supported by Edgewit"),
                        node.pos,
                    ));
                }
            },
        };
        Ok(())
    }
}

/// A fuzzy term on one field, or, from `query_string`, on several combined as `dis_max`.
#[derive(Debug, Clone, PartialEq)]
pub struct Fuzzy {
    /// The fields and their boosts.
    pub fields: Vec<(String, f32)>,
    pub value: String,
    pub options: Options,
    /// From `query_string`: the term is lowercased on `text` fields, as the standard analyzer normalizes it, and
    /// fields of other types are skipped when `lenient`.
    pub normalize: bool,
    pub lenient: bool,
    pub tie_breaker: f32,
    pub boost: f32,
}

/// Parses `{"fuzzy": {"field": "value"}}` and its long form.
///
/// # Errors
///
/// OpenSearch's errors for several fields, an unknown parameter, a missing value or an invalid fuzziness; Edgewit's
/// own for a scoring `rewrite` it does not have.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let field = one_field("fuzzy", body)?;
    let mut parsed = Fuzzy {
        fields: vec![(field.name.clone(), 1.0)],
        value: String::new(),
        options: Options::default(),
        normalize: false,
        lenient: false,
        tie_breaker: 0.0,
        boost: 1.0,
    };
    let mut value = None;
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let node = &param.value;
                match param.name.as_str() {
                    "value" if node.to_value().is_null() => {
                        return Err(IndexError::parsing(
                            "[fuzzy] unexpected token [VALUE_NULL] after [value]",
                            node.pos,
                        ));
                    }
                    "value" => value = Some(text(node)),
                    "boost" => parsed.boost = boost("fuzzy", node)?,
                    "_name" => {}
                    name => {
                        if !parsed.options.set("fuzzy", name, node)? {
                            return Err(unsupported("fuzzy", param));
                        }
                    }
                }
            }
        }
        None if field.value.to_value().is_null() => {
            return Err(IndexError::illegal_argument("query value cannot be null"));
        }
        None => value = Some(text(&field.value)),
    }
    parsed.value =
        value.ok_or_else(|| IndexError::illegal_argument("query value cannot be null"))?;
    Ok(Query::Fuzzy(parsed))
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is neither `keyword` nor `text`, a negative prefix length
/// or no expansions.
pub fn compile(ctx: &Context<'_>, query: &Fuzzy) -> Result<Compiled, IndexError> {
    let failed = |reason: String| shard_error(ctx, format!("failed to create query: {reason}"));
    let options = query.options;
    let prefix_length = usize::try_from(options.prefix_length)
        .map_err(|_| failed("prefixLength cannot be negative.".to_owned()))?;
    let max_expansions = usize::try_from(options.max_expansions)
        .ok()
        .filter(|size| *size > 0)
        .ok_or_else(|| failed("maxExpansions must be positive.".to_owned()))?;
    let rule = Rule {
        max_edits: options.fuzziness.distance(&query.value),
        prefix_length,
        transpositions: options.transpositions,
    };
    let size = match options.rewrite {
        Rewrite::Blended => Some(max_expansions),
        Rewrite::BlendedTop(size) => Some(size),
        Rewrite::Constant => None,
    };
    let mut compiled = Vec::new();
    for (name, weight) in &query.fields {
        let boost = query.boost * weight;
        let field = match fields::lookup(ctx.mappings, name) {
            None => continue,
            Some(FieldType::Keyword) => Field::Keyword,
            Some(FieldType::Text(_)) => Field::Text,
            Some(_) if query.lenient => continue,
            Some(other) => {
                return Err(failed(format!(
                    "Can only use fuzzy queries on keyword and text fields - not on [{name}] which is of type [{}]",
                    other.name()
                )));
            }
        };
        match super::compile::access::searched(ctx, name) {
            Err(_) if query.lenient => continue,
            checked => checked?,
        };
        // Lucene scans the doc values of a field without an index, and scores every match the same.
        let size = size.filter(|_| ctx.mappings.is_indexed(name));
        let value = if query.normalize && field == Field::Text {
            query.value.to_lowercase()
        } else {
            query.value.clone()
        };
        compiled.push(field.compile(ctx, name, &value, rule, size, boost)?);
    }
    Ok(match compiled.len() {
        0 => Box::new(EmptyQuery),
        1 => compiled.remove(0),
        _ => Box::new(DisMax {
            queries: compiled,
            tie_breaker: query.tie_breaker,
        }),
    })
}

/// The two kinds of field a fuzzy term reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Keyword,
    Text,
}

impl Field {
    fn compile(
        self,
        ctx: &Context<'_>,
        path: &str,
        value: &str,
        rule: Rule,
        size: Option<usize>,
        boost: f32,
    ) -> Result<Compiled, IndexError> {
        let field = match self {
            Self::Keyword => ctx.schema.fields,
            Self::Text => ctx.schema.text,
        };
        let term_of = |text: &str| {
            let mut term = Term::from_field_json_path(field, path, true);
            term.append_type_and_str(text);
            term
        };
        let base = term_of("");
        let base = base.serialized_value_bytes();
        let internal = |error: tantivy::TantivyError| shard_error(ctx, error.to_string());
        let found =
            terms::expand(ctx.searcher, field, base, value, rule, size).map_err(internal)?;
        if found.is_empty() {
            return Ok(Box::new(EmptyQuery));
        }
        if size.is_none() {
            let terms = found.iter().map(|term| term_of(&term.text));
            return Ok(Box::new(ConstScoreQuery::new(
                Box::new(TermSetQuery::new(terms)),
                boost,
            )));
        }
        // Lucene's `BlendedTermQuery`: every term scores with the largest document frequency among them.
        let terms: Vec<(Term, f32)> = found
            .iter()
            .map(|term| (term_of(&term.text), boost * term.boost))
            .collect();
        let max_doc_freq = terms
            .iter()
            .map(|(term, _)| doc_freq(ctx, term))
            .max()
            .unwrap_or(0);
        Ok(match self {
            Self::Text => {
                let stats = stats_of(ctx, path);
                let idf = stats.idf(max_doc_freq);
                let clauses = terms
                    .into_iter()
                    .map(|(term, boost)| Clause {
                        terms: vec![(term, 0)],
                        boost,
                        idf,
                        doc_freqs: vec![max_doc_freq],
                        slop: 0,
                    })
                    .collect();
                Box::new(TextQuery {
                    field,
                    path: path.to_owned(),
                    clauses,
                    minimum: 1,
                    stats,
                })
            }
            Self::Keyword => {
                let stats = keyword_stats(ctx, field, base, path).map_err(internal)?;
                let idf = stats.idf(max_doc_freq);
                Box::new(keyword::KeywordTerms {
                    field,
                    terms: terms
                        .into_iter()
                        .map(|(term, boost)| (term, boost * idf))
                        .collect(),
                    norm_inverse: keyword::KeywordTerms::norm_inverse(stats),
                })
            }
        })
    }
}

/// A keyword path's statistics: this shard's, or with `dfs_query_then_fetch` every shard's summed.
fn keyword_stats(
    ctx: &Context<'_>,
    field: tantivy::schema::Field,
    base: &[u8],
    path: &str,
) -> tantivy::Result<super::bm25::Stats> {
    let searchers = if ctx.peers.is_empty() {
        std::slice::from_ref(ctx.searcher)
    } else {
        ctx.peers
    };
    let mut sum = super::bm25::Stats::default();
    for searcher in searchers {
        let stats = keyword::stats(searcher, field, base, path)?;
        sum.doc_count += stats.doc_count;
        sum.sum_total_term_freq += stats.sum_total_term_freq;
    }
    Ok(sum)
}

#[cfg(test)]
mod tests;
