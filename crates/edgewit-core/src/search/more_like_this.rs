//! `more_like_this`: the documents that have the words which tell some texts or documents from others (ADR 0249). Every
//! shard chooses the words by its own documents, as OpenSearch's `MoreLikeThisQuery` does.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/more-like-this/>

use tantivy::query::EmptyQuery;

use super::{
    compile::{self, Compiled, Context},
    derived, minimum, outside,
    query::{Bool, Query},
    uncreated,
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
};

mod choose;
pub mod items;
mod parse;

pub use items::Item;
pub use parse::{item, listed, parse};

pub use choose::Shard;
use choose::{Counted, Skipped, choose};

/// How many words of a text are read.
const READ: usize = 5000;
/// The most clauses that a `bool` takes; the words after them are left out.
const CLAUSES: usize = 1024;
/// The limit on words that leaves none out.
const EVERY_WORD: usize = usize::MAX;

/// A `more_like_this` query. The documents in it are left out of what it finds by a clause beside it ([`parse`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MoreLikeThis {
    /// `None`: those that the index searches by default.
    pub fields: Option<Vec<String>>,
    pub like: Likes,
    pub unlike: Likes,
    pub limits: Limits,
    pub stop_words: Vec<String>,
    pub analyzer: Option<String>,
    pub minimum_should_match: String,
    /// How much more the words count that tell most; 0 when all count the same.
    pub boost_terms: f32,
    /// Whether a field that is neither `text` nor `keyword` is an error.
    pub is_strict: bool,
    pub boost: f32,
}

/// Texts and documents.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Likes {
    pub texts: Vec<String>,
    pub items: Vec<Item>,
}

/// Which words are chosen. A least of 0 or below is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub words: usize,
    pub min_in_like: i32,
    pub min_documents: i32,
    pub max_documents: i32,
    pub min_length: i32,
    pub max_length: i32,
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's for a field that is neither `text` nor `keyword`, for a text without a field, and for a
/// `minimum_should_match` that is none.
pub fn compile(ctx: &Context<'_>, query: &MoreLikeThis) -> Result<Compiled, IndexError> {
    match rewrite(ctx, query)? {
        Query::MatchNone => Ok(Box::new(EmptyQuery)),
        words => compile::compile(&words, ctx),
    }
}

/// The query that `query` stands for on a shard: a clause for each word that it chooses.
///
/// # Errors
///
/// As [`compile`].
pub fn rewrite(ctx: &Context<'_>, query: &MoreLikeThis) -> Result<Query, IndexError> {
    let failed = |why: &str| uncreated::refused(ctx, why);
    let fields = searched(ctx, query).map_err(|why| failed(&why))?;
    let Some(first) = fields.first() else {
        return Ok(Query::MatchNone);
    };
    let analyzer = |text: &str| words_of(ctx.mappings, first, query.analyzer.as_deref(), text);
    let of_items = |likes: &Likes| {
        items::words(ctx, &likes.items, query.fields.as_ref().map(|_| &*fields))
            .map_err(|why| uncreated::by(ctx, why))
    };

    let mut skipped = Skipped::new(&query.stop_words, query.limits);
    for text in &query.unlike.texts {
        skipped.add(first, analyzer(text)?);
    }
    let mut parts = Vec::new();
    if !query.like.items.is_empty() {
        let liked = of_items(&query.like)?;
        for (field, words) in of_items(&query.unlike)?.into_iter().flatten() {
            skipped.add(&field, words.into_keys());
        }
        let mut clauses = Vec::new();
        for (field, counted) in items::by_field(liked, &skipped) {
            let shard = Shard::of(ctx, std::slice::from_ref(&field))?;
            clauses.extend(choose(&shard, counted, query)?);
        }
        parts.extend(together(clauses, query)?);
    }
    if !query.like.texts.is_empty() {
        let mut counted = Counted::default();
        for text in &query.like.texts {
            for word in analyzer(text)?.into_iter().take(READ) {
                if !skipped.has(first, &word) {
                    counted.add(word, 1);
                }
            }
        }
        let clauses = choose(&Shard::of(ctx, &fields)?, counted, query)?;
        parts.extend(together(clauses, query)?);
    }
    let mut chosen = match parts.len() {
        0 => Query::MatchNone,
        1 => boosted(parts.remove(0), query.boost),
        _ => any(parts, None, query.boost),
    };
    if ctx.nesting.is_on_documents() && ctx.mappings.has_nested() {
        outside::mark(&mut chosen, ctx.mappings);
    }
    Ok(chosen)
}

/// `query` for any document or object with one of the words that it could choose, whichever those are.
#[must_use]
pub fn relaxed(query: &MoreLikeThis) -> MoreLikeThis {
    MoreLikeThis {
        limits: Limits {
            words: EVERY_WORD,
            min_in_like: 0,
            min_documents: 0,
            max_documents: i32::MAX,
            ..query.limits
        },
        minimum_should_match: "1".to_owned(),
        ..query.clone()
    }
}

/// The fields of `query` on an index; one that is not mapped stays, and finds nothing.
fn searched(ctx: &Context<'_>, query: &MoreLikeThis) -> Result<Vec<String>, String> {
    let Some(given) = &query.fields else {
        let defaults = ctx.names.default_fields().unwrap_or_default();
        let defaults: Vec<String> = defaults.into_iter().map(|(field, _)| field).collect();
        let is_any = matches!(&defaults[..], [] | [_]) && defaults.iter().all(|one| one == "*");
        if !is_any {
            return Ok(defaults);
        }
        if query.like.texts.is_empty() && query.unlike.texts.is_empty() {
            return Ok(vec!["*".to_owned()]);
        }
        return Err(
            "[more_like_this] query cannot infer the field to analyze the free text, you should update the \
             [index.query.default_field] index setting to a field that exists in the mapping or set the [fields] option \
             in the query."
                .to_owned(),
        );
    };
    let mut fields = Vec::with_capacity(given.len());
    for field in given {
        if has_words(ctx.mappings, field) {
            fields.push(ctx.mappings.target(field).into_owned());
        } else if query.is_strict {
            return Err(format!(
                "more_like_this only supports text/keyword fields: [{field}]"
            ));
        }
    }
    Ok(fields)
}

/// Whether the field at `path` is a `text` or a `keyword`, or is not there.
fn has_words(mappings: &Mappings, path: &str) -> bool {
    if fields::is_metadata(path) || derived::is_one(mappings, path) {
        return false;
    }
    match fields::lookup(mappings, path) {
        None | Some(FieldType::Object(_)) => true,
        Some(found) => matches!(mappings.type_name(path, found), "text" | "keyword"),
    }
}

/// The words of `text`, as a search of the field at `path` splits it, or the analyzer `named`. As in OpenSearch, an analyzer
/// that the index lacks changes nothing.
///
/// # Errors
///
/// OpenSearch's for a text that the analyzer cannot read.
pub fn words_of(
    mappings: &Mappings,
    path: &str,
    named: Option<&str>,
    text: &str,
) -> Result<Vec<String>, IndexError> {
    let analyzers = &mappings.analyzers;
    let split = |analyzer: Analyzer| {
        analyzer.check(text)?;
        let tokens = analyzer.analyze(text).into_iter();
        Ok(tokens.map(|token| token.text).collect())
    };
    if let Some(analyzer) = named.and_then(|name| analyzers.analyzer(name)) {
        return split(analyzer);
    }
    match fields::lookup(mappings, path) {
        Some(FieldType::Text(field)) => split(field.search_analyzer()),
        Some(FieldType::Keyword) => Ok(vec![mappings.normalize(path, text.to_owned())]),
        _ => {
            let analyzer = analyzers.default_search();
            split(analyzer.unwrap_or_else(|| analyzers.default_analyzer()))
        }
    }
}

/// `clauses` of which a document must match as many as `minimum` says; `None` without any.
fn together(mut clauses: Vec<Query>, query: &MoreLikeThis) -> Result<Option<Query>, IndexError> {
    let minimum = &query.minimum_should_match;
    if query.limits.words != EVERY_WORD {
        clauses.truncate(CLAUSES);
    }
    let least = minimum::parse(minimum, clauses.len())?;
    Ok(match clauses.len() {
        0 => None,
        1 if least <= 1 => clauses.pop(),
        _ => Some(any(clauses, Some(minimum.to_owned()), 1.0)),
    })
}

fn any(should: Vec<Query>, minimum_should_match: Option<String>, boost: f32) -> Query {
    Query::Bool(Bool {
        should,
        minimum_should_match,
        boost,
        ..Bool::default()
    })
}

fn boosted(mut query: Query, by: f32) -> Query {
    if let Query::Bool(Bool { boost, .. })
    | Query::Term { boost, .. }
    | Query::ConstantScore { boost, .. } = &mut query
    {
        *boost *= by;
    }
    query
}

/// `query` as Lucene shows it.
#[must_use]
pub fn shown(query: &MoreLikeThis) -> String {
    if query.like.texts.is_empty() {
        "like:null".to_owned()
    } else {
        format!("like:[{}]", query.like.texts.join(", "))
    }
}

#[cfg(test)]
mod tests;
