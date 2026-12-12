//! Full-text queries for one shard (ADR 0011): query text analyzed with the field's search analyzer and scored with
//! BM25 as OpenSearch scores it (`bm25`). On a field that is not `text`, `match` is a `term` query.

use tantivy::{
    Term,
    query::{AllQuery, ConstScoreQuery, EmptyQuery},
};

use super::{
    bm25::{Clause, Stats, TextQuery},
    compile::{self, Compiled, Context, shard_error},
    full_text::{Match, Operator},
};
use crate::{
    analysis::{Analyzer, Token},
    fields,
    mapping::{FieldType, TextField},
};

/// `term` on a `text` field: the exact token, scored with BM25.
#[must_use]
pub fn term(ctx: &Context<'_>, path: &str, token: &str, boost: f32) -> Compiled {
    let stats = Stats::collect(ctx.searcher, path);
    let clause = clause(ctx, path, &stats, &[(token, 0)], boost);
    Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses: vec![clause],
        minimum: 1,
        stats,
    })
}

/// A `match` query: on `text`, its analyzed terms combined with `operator` and `minimum_should_match`; on any
/// other field, a `term` query (with `lenient`, a value the field cannot hold matches nothing).
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`, and those of `term` on other fields.
pub fn match_query(ctx: &Context<'_>, query: &Match) -> Result<Compiled, crate::error::IndexError> {
    let path = query.field.as_str();
    let text_field = match fields::lookup(ctx.mappings, path) {
        Some(FieldType::Text(text)) => text,
        Some(_) => {
            return match compile::term(ctx, path, &query.query, query.boost) {
                Err(_) if query.lenient => Ok(Box::new(EmptyQuery)),
                other => other,
            };
        }
        None => return Ok(Box::new(EmptyQuery)),
    };
    let analyzer = analyzer(ctx, "match", query.analyzer.as_deref(), text_field)?;
    let tokens = analyzer.analyze(&compile::text(&query.query));
    if tokens.is_empty() {
        return Ok(if query.zero_terms_all {
            Box::new(ConstScoreQuery::new(Box::new(AllQuery), query.boost))
        } else {
            Box::new(EmptyQuery)
        });
    }
    let stats = Stats::collect(ctx.searcher, path);
    let minimum = match (&query.minimum_should_match, query.operator) {
        (_, Operator::And) => usize::MAX,
        (Some(spec), Operator::Or) => {
            super::boolean::minimum_should_match(spec, tokens.len()).max(1)
        }
        (None, Operator::Or) => 1,
    };
    // Lucene's `BooleanQuery.rewrite` merges repeated clauses into one with their boosts summed, unless a
    // `minimum_should_match` counts them.
    let clauses: Vec<Clause> = if minimum == 1 || minimum == usize::MAX {
        repeated(&tokens)
            .into_iter()
            .map(|(token, count)| {
                clause(
                    ctx,
                    path,
                    &stats,
                    &[(token, 0)],
                    query.boost * count_f32(count),
                )
            })
            .collect()
    } else {
        tokens
            .iter()
            .map(|token| clause(ctx, path, &stats, &[(&token.text, 0)], query.boost))
            .collect()
    };
    let minimum = minimum.min(clauses.len());
    Ok(Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses,
        minimum,
        stats,
    }))
}

/// The clauses of a `match` that Lucene builds as a pure disjunction (operator `or`, no `minimum_should_match`, no
/// boost, two or more distinct terms on a `text` field), one query per term, for a parent `bool` to inline.
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`.
pub fn disjunction_parts(
    ctx: &Context<'_>,
    query: &Match,
) -> Result<Option<Vec<Compiled>>, crate::error::IndexError> {
    let Some(FieldType::Text(text_field)) = fields::lookup(ctx.mappings, &query.field) else {
        return Ok(None);
    };
    if query.operator != Operator::Or
        || query.minimum_should_match.is_some()
        || query.boost.to_bits() != 1.0_f32.to_bits()
    {
        return Ok(None);
    }
    let analyzer = analyzer(ctx, "match", query.analyzer.as_deref(), text_field)?;
    let tokens = analyzer.analyze(&compile::text(&query.query));
    let repeated = repeated(&tokens);
    if repeated.len() < 2 {
        return Ok(None);
    }
    let stats = Stats::collect(ctx.searcher, &query.field);
    Ok(Some(
        repeated
            .into_iter()
            .map(|(token, count)| -> Compiled {
                Box::new(TextQuery {
                    field: ctx.schema.text,
                    path: query.field.clone(),
                    clauses: vec![clause(
                        ctx,
                        &query.field,
                        &stats,
                        &[(token, 0)],
                        count_f32(count),
                    )],
                    minimum: 1,
                    stats,
                })
            })
            .collect(),
    ))
}

/// The analyzer a query names, or the field's search analyzer.
fn analyzer(
    ctx: &Context<'_>,
    query: &str,
    name: Option<&str>,
    field: &TextField,
) -> Result<Analyzer, crate::error::IndexError> {
    match name {
        None => Ok(field.search_analyzer()),
        Some(name) if Analyzer::opensearch_only(name) => Err(shard_error(
            ctx,
            format!("[{query}] analyzer [{name}] is not supported by Edgewit"),
        )),
        Some(name) => Analyzer::named(name)
            .ok_or_else(|| shard_error(ctx, format!("[{query}] analyzer [{name}] not found"))),
    }
}

/// Each distinct token text, in first-seen order, with how often it occurs.
fn repeated(tokens: &[Token]) -> Vec<(&str, u16)> {
    let mut counts: Vec<(&str, u16)> = Vec::new();
    for token in tokens {
        match counts.iter_mut().find(|(text, _)| *text == token.text) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => counts.push((&token.text, 1)),
        }
    }
    counts
}

fn count_f32(count: u16) -> f32 {
    f32::from(count)
}

/// A clause of `terms` (text and relative position) in `path`, with its idf from `stats`.
fn clause(
    ctx: &Context<'_>,
    path: &str,
    stats: &Stats,
    terms: &[(&str, u32)],
    boost: f32,
) -> Clause {
    let terms: Vec<(Term, u32)> = terms
        .iter()
        .map(|(text, position)| (text_term(ctx, path, text), *position))
        .collect();
    let doc_freqs: Vec<u64> = terms
        .iter()
        .map(|(term, _)| ctx.searcher.doc_freq(term).unwrap_or(0))
        .collect();
    let idf = match doc_freqs.as_slice() {
        [doc_freq] => stats.idf(*doc_freq),
        _ => stats.phrase_idf(&doc_freqs),
    };
    Clause { terms, boost, idf }
}

/// The `_text` term of `token` at `path`.
fn text_term(ctx: &Context<'_>, path: &str, token: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.text, path, true);
    term.append_type_and_str(token);
    term
}

#[cfg(test)]
mod tests;
