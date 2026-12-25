//! Queries that stand for others, as those others, which columns can answer (ADR 0279).

use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::{
        by_word::{self, by_word},
        compile::{self, Context},
        full_text::Match,
        multi_match,
        query::{Bool, Query},
        query_string, text,
    },
};

/// `query`, on the objects of a `nested` field, with the queries that `query_string`, `multi_match` and `match` stand
/// for in their place. `None` when it has an error.
#[must_use]
pub fn plain(ctx: &Context<'_>, query: &Query) -> Option<Query> {
    let all = |queries: &[Query]| -> Option<Vec<Query>> {
        queries.iter().map(|query| plain(ctx, query)).collect()
    };
    Some(match query {
        Query::Bool(bool) => Query::Bool(Bool {
            must: all(&bool.must)?,
            filter: all(&bool.filter)?,
            should: all(&bool.should)?,
            must_not: all(&bool.must_not)?,
            minimum_should_match: bool.minimum_should_match.clone(),
            boost: bool.boost,
        }),
        Query::ConstantScore { filter, boost } => Query::ConstantScore {
            filter: Box::new(plain(ctx, filter)?),
            boost: *boost,
        },
        Query::DisMax {
            queries,
            tie_breaker,
            boost,
        } => Query::DisMax {
            queries: all(queries)?,
            tie_breaker: *tie_breaker,
            boost: *boost,
        },
        Query::FunctionScore(query) => {
            let mut scored = query.clone();
            scored.query = plain(ctx, &query.query)?;
            for function in &mut scored.functions {
                if let Some(filter) = &function.filter {
                    function.filter = Some(plain(ctx, filter)?);
                }
            }
            Query::FunctionScore(scored)
        }
        Query::Boosting(query) => {
            let mut lowered = query.clone();
            lowered.positive = plain(ctx, &query.positive)?;
            lowered.negative = plain(ctx, &query.negative)?;
            Query::Boosting(lowered)
        }
        Query::Nested(nested) => {
            let mut inside = nested.clone();
            *inside.query = plain(ctx, &nested.query)?;
            Query::Nested(inside)
        }
        Query::QueryString(query) => plain(ctx, &query_string::expand_inside(ctx, query).ok()?)?,
        Query::MultiMatch(query) => plain(ctx, &multi_match::as_queries(ctx, query)?)?,
        Query::Match(words) => match by_word(ctx.mappings, words) {
            // What fails would match nothing.
            Some(_) if words.lenient => query.clone(),
            Some(words) => plain(ctx, &words)?,
            None => value(ctx, words).unwrap_or_else(|| query.clone()),
        },
        Query::MatchPhrase(words) => match by_word::phrase(ctx.mappings, words) {
            Some(_) if words.lenient => query.clone(),
            Some(words) => plain(ctx, &words)?,
            None => {
                let words = Match {
                    boost: words.boost,
                    lenient: words.lenient,
                    ..Match::new(&words.field, words.query.clone())
                };
                value(ctx, &words).unwrap_or_else(|| query.clone())
            }
        },
        other => other.clone(),
    })
}

/// The `term` that `query` is on a field that is no text.
fn value(ctx: &Context<'_>, query: &Match) -> Option<Query> {
    let field = fields::lookup(ctx.mappings, &query.field)?;
    if matches!(field, FieldType::Text(_) | FieldType::Completion(_)) {
        return None;
    }
    let value = text::read(field, &query.query).into_owned();
    if query.lenient && compile::term(ctx, &query.field, &value, 1.0).is_err() {
        return Some(Query::MatchNone);
    }
    Some(Query::Term {
        field: query.field.clone(),
        value,
        boost: query.boost,
    })
}

/// Whether the values of the field at `path` are keywords, all of them in its column.
#[must_use]
pub fn is_keyword(mappings: &Mappings, path: &str) -> bool {
    let field = fields::lookup(mappings, path);
    field.is_some_and(|field| {
        matches!(field, FieldType::Keyword)
            && mappings.type_name(path, field) == field.name()
            && mappings.target(path) == path
    })
}
