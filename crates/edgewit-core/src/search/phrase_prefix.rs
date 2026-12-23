//! `match_phrase_prefix` (OpenSearch Dashboards' saved-object search): a phrase whose last term is a prefix, as
//! Lucene's `MultiPhraseQuery` runs it. The last term is expanded to at most `max_expansions` indexed terms, in term
//! order, and the query matches the phrase with any of them.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match-phrase-prefix/>

use std::collections::BTreeSet;

use tantivy::{
    Term,
    query::{AllQuery, ConstScoreQuery, EmptyQuery},
};

use super::{
    compile::{Compiled, Context, shard_error},
    full_text::{no_null, one_field, slop, text},
    query::{Query, boost, unsupported},
};
use crate::stop::Pace;
use crate::{error::IndexError, fields, json_tree::Node, mapping::FieldType};

/// OpenSearch's default `max_expansions`.
pub(super) const MAX_EXPANSIONS: usize = 50;

/// A parsed `match_phrase_prefix`.
#[derive(Debug, Clone, PartialEq)]
pub struct PhrasePrefix {
    pub field: String,
    pub query: String,
    pub slop: u32,
    pub max_expansions: usize,
    pub analyzer: Option<String>,
    /// `zero_terms_query: all`: a query that analyzes to no terms matches every document.
    pub zero_terms_all: bool,
    /// A field that is not `text` matches nothing instead of failing (`multi_match` only).
    pub lenient: bool,
    pub boost: f32,
}

/// Parses `{"match_phrase_prefix": {"field": "text"}}` or its long form with `query`, `slop`, `max_expansions`,
/// `analyzer` and `boost`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, `illegal_argument_exception` for a missing query.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let field = one_field("match_phrase_prefix", body)?;
    let mut parsed = PhrasePrefix {
        field: field.name.clone(),
        query: String::new(),
        slop: 0,
        max_expansions: MAX_EXPANSIONS,
        analyzer: None,
        zero_terms_all: false,
        lenient: false,
        boost: 1.0,
    };
    let mut query = None;
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let value = no_null("match_phrase_prefix", param)?;
                match param.name.as_str() {
                    "query" => query = Some(text(value)),
                    "slop" => parsed.slop = slop("match_phrase_prefix", value)?,
                    "max_expansions" => {
                        parsed.max_expansions = text(value)
                            .parse()
                            .map_err(|_| IndexError::number_format(&text(value)))?;
                    }
                    "analyzer" => parsed.analyzer = Some(text(value)),
                    "boost" => parsed.boost = boost("match_phrase_prefix", value)?,
                    "_name" | "zero_terms_query" => {}
                    _ => return Err(unsupported("match_phrase_prefix", param)),
                }
            }
        }
        None => query = Some(text(&field.value)),
    }
    parsed.query = query.ok_or_else(|| {
        IndexError::illegal_argument("[match_phrase_prefix] requires query value")
    })?;
    Ok(Query::PhrasePrefix(parsed))
}

/// The query on this shard.
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`, or a field that is not `text`.
pub fn compile(ctx: &Context<'_>, query: &PhrasePrefix) -> Result<Compiled, IndexError> {
    match fields::lookup(ctx.mappings, &query.field) {
        Some(FieldType::Text(_)) => {}
        None | Some(FieldType::Object(_)) => return Ok(Box::new(EmptyQuery)),
        Some(_) if query.lenient => return Ok(Box::new(EmptyQuery)),
        Some(other) => {
            return Err(shard_error(
                ctx,
                format!(
                    "failed to create query: Can only use phrase prefix queries on text fields - not on [{}] which is of type [{}]",
                    query.field,
                    if query.field == fields::ROUTING {
                        fields::ROUTING
                    } else {
                        other.name()
                    }
                ),
            ));
        }
    }
    let tokens = super::text::tokens(ctx, &query.field, query.analyzer.as_deref(), &query.query)?;
    let Some((last, before)) = tokens.split_last() else {
        return Ok(if query.zero_terms_all {
            Box::new(ConstScoreQuery::new(Box::new(AllQuery), query.boost))
        } else {
            Box::new(EmptyQuery)
        });
    };
    if !before.is_empty() {
        match super::compile::access::check_phrase(ctx, &query.field, tokens.len()) {
            Err(_) if query.lenient => return Ok(Box::new(EmptyQuery)),
            checked => checked?,
        }
    }
    let expansions = expand(ctx, &query.field, &last.0, query.max_expansions);
    if expansions.is_empty() {
        return Ok(Box::new(EmptyQuery));
    }
    Ok(super::text::phrase_prefix(
        ctx,
        &query.field,
        (before, &expansions, last.1),
        query.slop,
        query.boost,
    ))
}

/// The indexed tokens of `path` that start with `prefix`, in term order, at most `max` of them.
fn expand(ctx: &Context<'_>, path: &str, prefix: &str, max: usize) -> Vec<String> {
    let mut base = Term::from_field_json_path(ctx.schema.text, path, true);
    base.append_type_and_str("");
    let start = base.serialized_value_bytes().len();
    let mut wanted = base.serialized_value_bytes().to_vec();
    wanted.extend_from_slice(prefix.as_bytes());
    let mut found = BTreeSet::new();
    let mut pace = Pace::default();
    for reader in ctx.searcher.segment_readers() {
        let Ok(index) = reader.inverted_index(ctx.schema.text) else {
            continue;
        };
        let Ok(mut stream) = index.terms().range().ge(&wanted).into_stream() else {
            continue;
        };
        while !pace.late() && stream.advance() {
            let key = stream.key();
            if !key.starts_with(&wanted) {
                break;
            }
            if let Ok(token) = std::str::from_utf8(&key[start..]) {
                found.insert(token.to_owned());
            }
            if found.len() >= max
                && found
                    .last()
                    .is_some_and(|last| last.as_bytes() <= &key[start..])
            {
                break;
            }
        }
    }
    found.into_iter().take(max).collect()
}
