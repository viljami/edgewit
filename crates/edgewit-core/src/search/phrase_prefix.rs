//! `match_phrase_prefix` (OpenSearch Dashboards' saved-object search): a phrase whose last term is a prefix, as
//! Lucene's `MultiPhraseQuery` runs it. The last term is expanded to at most `max_expansions` indexed terms, in term
//! order, and the query matches the phrase with any of them.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match-phrase-prefix/>

use tantivy::query::{AllQuery, ConstScoreQuery, EmptyQuery};

use super::{
    compile::{
        self, Compiled, Context,
        access::{no_phrases, no_positions},
    },
    full_text::{one_field, scalar, short, slop, text, zero_terms},
    given,
    places::{Place, Places},
    query::{Query, boost, unsupported},
    text::lenient,
    uncreated,
};
use crate::{
    error::IndexError,
    fields,
    json_tree::Node,
    mapping::{FieldType, Seeks},
};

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
    if let Some(params) = field.value.fields() {
        for param in params {
            let value = scalar("match_phrase_prefix", param)?;
            match param.name.as_str() {
                "query" => query = Some(text(value)),
                "slop" => parsed.slop = slop("match_phrase_prefix", value)?,
                "max_expansions" => {
                    parsed.max_expansions = usize::try_from(given::int(value)?).map_err(|_| {
                        IndexError::illegal_argument("No negative maxExpansions allowed.")
                    })?;
                }
                "analyzer" => parsed.analyzer = Some(text(value)),
                "boost" => parsed.boost = boost("match_phrase_prefix", value)?,
                "zero_terms_query" => drop(zero_terms(value)?),
                "_name" => {}
                _ => return Err(unsupported("match_phrase_prefix", param)),
            }
        }
    } else {
        let value = short(&field.value)?;
        query = (!value.is_null()).then(|| compile::text(&value));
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
        Some(FieldType::Keyword | FieldType::Binary(_) | FieldType::Hll(_))
            if is_phrase(ctx, &query.field, query.analyzer.as_deref(), &query.query) =>
        {
            return Err(no_positions(ctx, &query.field));
        }
        Some(other) => {
            return Err(uncreated::refused(
                ctx,
                format!(
                    "Can only use phrase prefix queries on text fields - not on [{}] which is of type [{}]",
                    query.field,
                    fields::metadata(&query.field)
                        .unwrap_or_else(|| ctx.mappings.type_name(&query.field, other))
                ),
            ));
        }
    }
    if let Some(words) = super::by_word::phrase_prefix(ctx.mappings, query) {
        return lenient(super::compile::compile(&words, ctx), query.lenient);
    }
    let tokens = super::text::tokens(
        ctx,
        &query.field,
        query.analyzer.as_deref(),
        &query.query,
        Seeks::Phrase,
    )?;
    if tokens.is_empty() {
        return Ok(if query.zero_terms_all {
            Box::new(ConstScoreQuery::new(Box::new(AllQuery), query.boost))
        } else {
            Box::new(EmptyQuery)
        });
    }
    if ctx.mappings.is_starts(&query.field) {
        let refused = no_phrases(ctx, &query.field, "phrase prefix");
        return lenient(Err(refused), query.lenient);
    }
    let places = tokens.into_iter().map(|(word, position)| Place {
        words: vec![word],
        position,
    });
    let phrase = Places {
        field: query.field.clone(),
        places: places.collect(),
        slop: query.slop,
        max_expansions: Some(query.max_expansions),
        boost: query.boost,
    };
    lenient(super::places::compile(ctx, &phrase), query.lenient)
}

/// Whether `text` is several words to the `analyzer` that the query names, or to the one of the field at `path`: a
/// phrase, which a field without the places of its words cannot be searched for.
pub(super) fn is_phrase(ctx: &Context<'_>, path: &str, analyzer: Option<&str>, text: &str) -> bool {
    let analyzers = &ctx.mappings.analyzers;
    let analyzer = match (analyzer, fields::lookup(ctx.mappings, path)) {
        (Some(name), _) => analyzers.analyzer(name),
        (None, Some(FieldType::Binary(_) | FieldType::Hll(_))) => {
            Some(analyzers.default_analyzer())
        }
        (None, _) => ctx.mappings.keyword_analyzer(path),
    };
    let tokens = analyzer.map(|analyzer| analyzer.analyze(text));
    let last = tokens.as_ref().and_then(|tokens| tokens.last());
    last.is_some_and(|last| last.position > 0)
}
