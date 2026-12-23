//! Full-text queries for one shard (ADR 0011): query text analyzed with the field's search analyzer and scored with
//! BM25 as OpenSearch scores it (`bm25`). On a field that is not `text`, `match` is a `term` query.

use tantivy::{
    Term,
    query::{AllQuery, ConstScoreQuery, EmptyQuery},
};

use super::{
    bm25::{Clause, Stats, TextQuery},
    boolean::minimum_should_match,
    by_word::by_word,
    compile::{self, Compiled, Context, shard_error},
    full_text::{Match, MatchPhrase, Operator},
};
use crate::{
    analysis::{Analyzer, Token},
    fields,
    mapping::{FieldType, TextField},
};

/// `term` on a `text` field: the exact token, scored with BM25.
#[must_use]
pub fn term(ctx: &Context<'_>, path: &str, token: &str, boost: f32) -> Compiled {
    let stats = stats_of(ctx, path);
    let clause = clause(ctx, path, &stats, &[(token, 0)], boost);
    Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses: vec![clause],
        minimum: 1,
        stats,
    })
}

/// What analyzing a full-text query's text gives: tokens to search a `text` field for, or the whole query already.
enum Analyzed {
    Tokens(Vec<Token>),
    Done(Compiled),
}

/// The settings a full-text query analyzes its text with.
struct Analysis<'q> {
    name: &'q str,
    field: &'q str,
    query: &'q serde_json::Value,
    analyzer: Option<&'q str>,
    boost: f32,
    zero_terms_all: bool,
    lenient: bool,
}

/// Analyzes a full-text query's text for a `text` field. On another field the query is a `term` query (with
/// `lenient`, a value the field cannot hold matches nothing); text without tokens matches nothing, or everything
/// with `zero_terms_query: all`.
fn analyze(ctx: &Context<'_>, query: &Analysis<'_>) -> Result<Analyzed, crate::error::IndexError> {
    let text_field = match fields::lookup(ctx.mappings, query.field) {
        Some(FieldType::Text(text)) => text,
        Some(_) => {
            return Ok(Analyzed::Done(
                match compile::term(ctx, query.field, query.query, query.boost) {
                    Err(_) if query.lenient => Box::new(EmptyQuery),
                    other => other?,
                },
            ));
        }
        None => return Ok(Analyzed::Done(Box::new(EmptyQuery))),
    };
    let analyzer = analyzer(ctx, query.name, query.analyzer, text_field)?;
    let tokens = analyzer.analyze(&compile::text(query.query));
    if !tokens.is_empty() {
        let phrase = if query.name == "match_phrase" {
            tokens.len()
        } else {
            1
        };
        return match compile::access::check_phrase(ctx, query.field, phrase) {
            Err(_) if query.lenient => Ok(Analyzed::Done(Box::new(EmptyQuery))),
            checked => checked.map(|()| Analyzed::Tokens(tokens)),
        };
    }
    Ok(Analyzed::Done(if query.zero_terms_all {
        Box::new(ConstScoreQuery::new(Box::new(AllQuery), query.boost))
    } else {
        Box::new(EmptyQuery)
    }))
}

/// A `match_phrase` query: on `text`, its analyzed terms at their relative positions, within `slop` moves; one
/// term is a `term` query. On any other field, a `term` query.
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`, and those of `term` on other fields.
pub fn match_phrase(
    ctx: &Context<'_>,
    query: &MatchPhrase,
) -> Result<Compiled, crate::error::IndexError> {
    let analysis = Analysis {
        name: "match_phrase",
        field: &query.field,
        query: &query.query,
        analyzer: query.analyzer.as_deref(),
        boost: query.boost,
        zero_terms_all: query.zero_terms_all,
        lenient: query.lenient,
    };
    let tokens = match analyze(ctx, &analysis)? {
        Analyzed::Tokens(tokens) => tokens,
        Analyzed::Done(compiled) => return Ok(compiled),
    };
    let path = query.field.as_str();
    let start = tokens.first().map_or(0, |token| token.position);
    let terms: Vec<(&str, u32)> = tokens
        .iter()
        .map(|token| (token.text.as_str(), token.position - start))
        .collect();
    let stats = stats_of(ctx, path);
    let mut clause = clause(ctx, path, &stats, &terms, query.boost);
    clause.slop = query.slop;
    Ok(Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses: vec![clause],
        minimum: 1,
        stats,
    }))
}

/// A `match` query: on `text`, its analyzed terms combined with `operator` and `minimum_should_match`; on any
/// other field, a `term` query (with `lenient`, a value the field cannot hold matches nothing).
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`, and those of `term` on other fields.
pub fn match_query(ctx: &Context<'_>, query: &Match) -> Result<Compiled, crate::error::IndexError> {
    if let Some(words) = by_word(ctx.mappings, query) {
        return match compile::compile(&words, ctx) {
            Err(_) if query.lenient => Ok(Box::new(EmptyQuery)),
            compiled => compiled,
        };
    }
    let analysis = Analysis {
        name: query.name(),
        field: &query.field,
        query: &query.query,
        analyzer: query.analyzer.as_deref(),
        boost: query.boost,
        zero_terms_all: query.zero_terms_all,
        lenient: query.lenient,
    };
    let tokens = match analyze(ctx, &analysis)? {
        Analyzed::Tokens(tokens) => tokens,
        Analyzed::Done(compiled) => return Ok(compiled),
    };
    super::limits::check_clauses(ctx, tokens.len())?;
    let path = query.field.as_str();
    let stats = stats_of(ctx, path);
    // How many clauses must match; `None` for all. One token is a term query, which `minimum_should_match`
    // leaves alone; with `and` it counts the optional clauses, of which there are none.
    let minimum = match (&query.minimum_should_match, query.operator) {
        _ if tokens.len() == 1 => Some(1),
        (Some(spec), Operator::And) if minimum_should_match(spec, 0) > 0 => {
            return Ok(Box::new(EmptyQuery));
        }
        (_, Operator::And) => None,
        (Some(spec), Operator::Or) => Some(minimum_should_match(spec, tokens.len()).max(1)),
        (None, Operator::Or) => Some(1),
    };
    // Lucene's `BooleanQuery.rewrite` merges repeated clauses into one with their boosts summed, unless a
    // `minimum_should_match` counts them. One that asks for every clause makes them all required first, and
    // required clauses merge too.
    let every = minimum == Some(tokens.len());
    let minimum = if every { None } else { minimum };
    let clauses: Vec<Clause> = if minimum.is_none_or(|minimum| minimum == 1) {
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
    let minimum = minimum.unwrap_or(clauses.len());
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
    if !ctx.mappings.is_indexed(&query.field)
        || query.operator != Operator::Or
        || query.boost.to_bits() != 1.0_f32.to_bits()
    {
        return Ok(None);
    }
    let analyzer = analyzer(ctx, "match", query.analyzer.as_deref(), text_field)?;
    let tokens = analyzer.analyze(&compile::text(&query.query));
    // A `minimum_should_match` above 1 makes it no pure disjunction.
    if query
        .minimum_should_match
        .as_deref()
        .is_some_and(|spec| minimum_should_match(spec, tokens.len()) > 1)
    {
        return Ok(None);
    }
    let repeated = repeated(&tokens);
    if repeated.len() < 2 {
        return Ok(None);
    }
    let stats = stats_of(ctx, &query.field);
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
    name.map_or_else(
        || Ok(field.search_analyzer()),
        |name| named_analyzer(ctx, query, name),
    )
}

/// The analyzer `name` of the query `query`.
///
/// # Errors
///
/// `query_shard_exception` when there is none.
pub(super) fn named_analyzer(
    ctx: &Context<'_>,
    query: &str,
    name: &str,
) -> Result<Analyzer, crate::error::IndexError> {
    if Analyzer::opensearch_only(name) {
        return Err(shard_error(
            ctx,
            format!("[{query}] analyzer [{name}] is not supported by Edgewit"),
        ));
    }
    Analyzer::named(name)
        .ok_or_else(|| shard_error(ctx, format!("[{query}] analyzer [{name}] not found")))
}

/// Each distinct token text, in first-seen order, with how often it occurs.
fn repeated(tokens: &[Token]) -> Vec<(&str, u16)> {
    let mut counts: Vec<(&str, u16)> = Vec::new();
    // Where each word is in `counts`, so a long query is not read once per word.
    let mut places: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for token in tokens {
        if let Some(&place) = places.get(token.text.as_str()) {
            counts[place].1 = counts[place].1.saturating_add(1);
        } else {
            places.insert(&token.text, counts.len());
            counts.push((&token.text, 1));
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
    let doc_freqs: Vec<u64> = terms.iter().map(|(term, _)| doc_freq(ctx, term)).collect();
    let idf = match doc_freqs.as_slice() {
        [doc_freq] => stats.idf(*doc_freq),
        _ => stats.phrase_idf(&doc_freqs),
    };
    Clause {
        terms,
        others: Vec::new(),
        boost,
        idf,
        doc_freqs,
        slop: 0,
    }
}

/// How many documents hold `word` at `path`.
pub(super) fn term_doc_freq(ctx: &Context<'_>, path: &str, word: &str) -> u64 {
    doc_freq(ctx, &text_term(ctx, path, word))
}

/// `word` at `path`, weighed as if `doc_freq` documents held it.
pub(super) fn term_among(
    ctx: &Context<'_>,
    path: &str,
    word: &str,
    (doc_freq, stats): (u64, Stats),
    boost: f32,
) -> Compiled {
    Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses: vec![Clause {
            terms: vec![(text_term(ctx, path, word), 0)],
            others: Vec::new(),
            boost,
            idf: stats.idf(doc_freq),
            doc_freqs: vec![doc_freq],
            slop: 0,
        }],
        minimum: 1,
        stats,
    })
}

/// The collection statistics text scores with: this shard's, or with `dfs_query_then_fetch` every shard's summed.
pub(super) fn stats_of(ctx: &Context<'_>, path: &str) -> Stats {
    ctx.weighed_by()
        .iter()
        .map(|searcher| Stats::collect(searcher, path))
        .fold(Stats::default(), |sum, stats| Stats {
            doc_count: sum.doc_count + stats.doc_count,
            sum_total_term_freq: sum.sum_total_term_freq + stats.sum_total_term_freq,
        })
}

/// How many documents hold `term`: on this shard, or with `dfs_query_then_fetch` on every shard.
pub(super) fn doc_freq(ctx: &Context<'_>, term: &Term) -> u64 {
    ctx.weighed_by()
        .iter()
        .map(|searcher| searcher.doc_freq(term).unwrap_or(0))
        .sum()
}

/// The tokens of `text` for the `text` field at `path`, with their positions from the first: what a phrase query
/// on it searches for.
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`.
pub(super) fn tokens(
    ctx: &Context<'_>,
    path: &str,
    analyzer_name: Option<&str>,
    text: &str,
) -> Result<Vec<(String, u32)>, crate::error::IndexError> {
    let Some(FieldType::Text(field)) = fields::lookup(ctx.mappings, path) else {
        return Ok(Vec::new());
    };
    let tokens = analyzer(ctx, "match_phrase_prefix", analyzer_name, field)?.analyze(text);
    let start = tokens.first().map_or(0, |token| token.position);
    Ok(tokens
        .into_iter()
        .map(|token| (token.text, token.position - start))
        .collect())
}

/// The phrase `before` (tokens at their positions) and then any of `ends` at `position`, within `slop` moves, scored as
/// Lucene's `MultiPhraseQuery`: with the idf of every term. Without `before`, any of `ends`, whose scores are summed.
pub(super) fn phrase_prefix(
    ctx: &Context<'_>,
    path: &str,
    (before, ends, position): (&[(String, u32)], &[String], u32),
    slop: u32,
    boost: f32,
) -> Compiled {
    let stats = stats_of(ctx, path);
    let clauses = match ends.split_first() {
        Some((end, others)) if !before.is_empty() => {
            let mut terms: Vec<(&str, u32)> = before
                .iter()
                .map(|(text, position)| (text.as_str(), *position))
                .collect();
            terms.push((end, position));
            let mut phrase = clause(ctx, path, &stats, &terms, boost);
            phrase.slop = slop;
            phrase.others = others
                .iter()
                .map(|text| text_term(ctx, path, text))
                .collect();
            phrase
                .doc_freqs
                .extend(phrase.others.iter().map(|term| doc_freq(ctx, term)));
            phrase.idf = stats.phrase_idf(&phrase.doc_freqs);
            vec![phrase]
        }
        _ => ends
            .iter()
            .map(|end| clause(ctx, path, &stats, &[(end, 0)], boost))
            .collect(),
    };
    Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses,
        minimum: 1,
        stats,
    })
}

/// The `_text` term of `token` at `path`.
fn text_term(ctx: &Context<'_>, path: &str, token: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.text, path, true);
    term.append_type_and_str(token);
    term
}

#[cfg(test)]
mod tests;
