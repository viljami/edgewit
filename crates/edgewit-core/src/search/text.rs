//! Full-text queries for one shard (ADR 0011): query text analyzed with the field's search analyzer and scored with
//! BM25 as OpenSearch scores it (`bm25`). On a field that is not `text`, `match` is a `term` query.

use std::convert::Infallible;

use tantivy::{
    Searcher, Term,
    query::{AllQuery, ConstScoreQuery, EmptyQuery},
};

use super::{
    bm25::{Clause, Stats, TextQuery},
    by_word::{self, by_word},
    compile::{self, Compiled, Context, shard_error},
    full_text::{Match, MatchPhrase, Operator},
    minimum, pairs,
    statistics::Key,
    unreadable,
};
use crate::{
    analysis::{Analyzer, Token},
    fields,
    mapping::{FieldType, Seeks, TextField},
};

/// `term` on a `text` field: the exact token, scored with BM25.
#[must_use]
pub fn term(ctx: &Context<'_>, path: &str, token: &str, boost: f32) -> Compiled {
    let stats = stats_of(ctx, path);
    let clause = clause(ctx, path, &stats, &[(token, 0)], boost);
    let query = TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses: vec![clause],
        minimum: 1,
        boost: 1.0,
        stats,
    };
    scored(ctx, query, boost)
}

/// `query`, with `boost` as the score of whatever it finds in a `match_only_text` field.
pub(super) fn scored(ctx: &Context<'_>, query: TextQuery, boost: f32) -> Compiled {
    if fields::is_match_only(ctx.mappings, &query.path) {
        Box::new(ConstScoreQuery::new(Box::new(query), boost))
    } else {
        Box::new(query)
    }
}

/// What analyzing a full-text query's text gives: tokens to search a `text` field for, or the whole query already.
enum Analyzed {
    /// And the first position after the text.
    Tokens(Vec<Token>, u32),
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
        Some(FieldType::Completion(field)) => {
            let analyzer = match query.analyzer {
                None => None,
                Some(name) => Some(ctx.mappings.analyzers.analyzer(name).ok_or_else(|| {
                    let why = format!("[{}] analyzer [{name}] not found", query.name);
                    shard_error(ctx, why)
                })?),
            };
            let text = compile::text(query.query);
            return Ok(Analyzed::Done(compile::completion::matching(
                ctx,
                (query.field, field),
                (&text, analyzer),
                query.boost,
            )));
        }
        Some(field) => {
            // OpenSearch reads a number as a text here, which its errors show.
            let read = match field {
                FieldType::Integer | FieldType::Short | FieldType::Byte => {
                    &compile::text(query.query).into()
                }
                _ => query.query,
            };
            return Ok(Analyzed::Done(
                match compile::term(ctx, query.field, read, query.boost) {
                    Err(_) if query.lenient => Box::new(EmptyQuery),
                    other => other?,
                },
            ));
        }
        None => return Ok(Analyzed::Done(Box::new(EmptyQuery))),
    };
    let seeks = if query.name == "match_phrase" {
        Seeks::Phrase
    } else {
        Seeks::Words
    };
    let analyzer = analyzer(ctx, query.name, query.analyzer, text_field, seeks)?;
    let text = compile::text(query.query);
    unreadable::check(ctx, &analyzer, &text)?;
    let (tokens, end) = analyzer.analyze_to_end(&text);
    if !tokens.is_empty() {
        let phrase = if query.name == "match_phrase" {
            tokens.len()
        } else {
            1
        };
        return match compile::access::check_phrase(ctx, query.field, phrase) {
            Err(_) if query.lenient => Ok(Analyzed::Done(Box::new(EmptyQuery))),
            checked => checked.map(|()| Analyzed::Tokens(tokens, end)),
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
    if let Some(words) = by_word::phrase(ctx.mappings, query) {
        return lenient(compile::compile(&words, ctx), query.lenient);
    }
    let analysis = Analysis {
        name: "match_phrase",
        field: &query.field,
        query: &query.query,
        analyzer: query.analyzer.as_deref(),
        boost: query.boost,
        zero_terms_all: query.zero_terms_all,
        lenient: query.lenient,
    };
    let (tokens, end) = match analyze(ctx, &analysis)? {
        Analyzed::Tokens(tokens, end) => (tokens, end),
        Analyzed::Done(compiled) => return Ok(compiled),
    };
    let pairs = pairs::of_words(ctx.mappings, (&query.field, query.slop), &tokens, end);
    let (path, tokens) = match &pairs {
        Some((path, pairs)) => (path.as_str(), pairs),
        None => (query.field.as_str(), &tokens),
    };
    let start = tokens.first().map_or(0, |token| token.position);
    let terms: Vec<(&str, u32)> = tokens
        .iter()
        .map(|token| (token.text.as_str(), token.position - start))
        .collect();
    let stats = stats_of(ctx, path);
    let mut clause = clause(ctx, path, &stats, &terms, query.boost);
    clause.slop = query.slop;
    let found = TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses: vec![clause],
        minimum: 1,
        boost: 1.0,
        stats,
    };
    Ok(scored(ctx, found, query.boost))
}

/// A `match` query: on `text`, its analyzed terms combined with `operator` and `minimum_should_match`; on any
/// other field, a `term` query (with `lenient`, a value the field cannot hold matches nothing).
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`, and those of `term` on other fields.
pub fn match_query(ctx: &Context<'_>, query: &Match) -> Result<Compiled, crate::error::IndexError> {
    if let Some(words) = by_word(ctx.mappings, query) {
        return lenient(compile::compile(&words, ctx), query.lenient);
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
        Analyzed::Tokens(tokens, _) => tokens,
        Analyzed::Done(compiled) => return Ok(compiled),
    };
    super::limits::check_clauses(ctx, tokens.len())?;
    let path = query.field.as_str();
    let stats = stats_of(ctx, path);
    // How many clauses must match; `None` for all. One token is a term query, which `minimum_should_match`
    // leaves alone; with `and` it counts the optional clauses, of which there are none.
    let least = |spec: &String, count| minimum::required(ctx, spec, count);
    let minimum = match (&query.minimum_should_match, query.operator) {
        _ if tokens.len() == 1 => Some(1),
        (Some(spec), Operator::And) if least(spec, 0)? > 0 => {
            return Ok(Box::new(EmptyQuery));
        }
        (_, Operator::And) => None,
        (Some(spec), Operator::Or) => Some(least(spec, tokens.len())?.max(1)),
        (None, Operator::Or) => Some(1),
    };
    // Lucene's `BooleanQuery.rewrite` merges repeated clauses into one with their boosts summed, unless a
    // `minimum_should_match` counts them. One that asks for every clause makes them all required first, and
    // required clauses merge too.
    let every = minimum == Some(tokens.len());
    let minimum = if every { None } else { minimum };
    let words = if minimum.is_none_or(|minimum| minimum == 1) {
        repeated(&tokens)
    } else {
        tokens
            .iter()
            .map(|token| (token.text.as_str(), 1))
            .collect()
    };
    // The boost of one word is its own, that of several is around them.
    let (own, boost) = match words.as_slice() {
        [_] => (query.boost, 1.0),
        _ => (1.0, query.boost),
    };
    let clauses: Vec<Clause> = words
        .into_iter()
        .map(|(word, count)| clause(ctx, path, &stats, &[(word, 0)], own * count_f32(count)))
        .collect();
    let minimum = minimum.unwrap_or(clauses.len());
    if minimum > clauses.len() {
        return Ok(Box::new(EmptyQuery));
    }
    Ok(Box::new(TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses,
        minimum,
        boost,
        stats,
    }))
}

/// `compiled`, or with `is_lenient` nothing where it fails.
pub(super) fn lenient(
    compiled: Result<Compiled, crate::error::IndexError>,
    is_lenient: bool,
) -> Result<Compiled, crate::error::IndexError> {
    match compiled {
        Err(_) if is_lenient => Ok(Box::new(EmptyQuery)),
        compiled => compiled,
    }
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
    if text_field.match_only
        || !ctx.mappings.is_indexed(&query.field)
        || query.operator != Operator::Or
        || query.boost.to_bits() != 1.0_f32.to_bits()
    {
        return Ok(None);
    }
    let analyzer = analyzer(
        ctx,
        "match",
        query.analyzer.as_deref(),
        text_field,
        Seeks::Words,
    )?;
    let text = compile::text(&query.query);
    unreadable::check(ctx, &analyzer, &text)?;
    let tokens = analyzer.analyze(&text);
    // A `minimum_should_match` above 1 makes it no pure disjunction.
    if query
        .minimum_should_match
        .as_deref()
        .is_some_and(|spec| !minimum::is_any_enough(spec, tokens.len()))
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
                    boost: 1.0,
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
    seeks: Seeks,
) -> Result<Analyzer, crate::error::IndexError> {
    name.map_or_else(
        || Ok(field.analyzer_of(seeks)),
        |name| named_analyzer(ctx, query, "analyzer", name),
    )
}

/// The analyzer `name` that `param` of the query `query` gives.
///
/// # Errors
///
/// `query_shard_exception` when there is none.
pub(super) fn named_analyzer(
    ctx: &Context<'_>,
    query: &str,
    param: &str,
    name: &str,
) -> Result<Analyzer, crate::error::IndexError> {
    ctx.mappings
        .analyzers
        .analyzer(name)
        .ok_or_else(|| shard_error(ctx, format!("[{query}] {param} [{name}] not found")))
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
    // The boost of a field is that of its words, not of its phrases.
    let (idf, boost) = match doc_freqs.as_slice() {
        [doc_freq] => (stats.idf(*doc_freq), boost * ctx.mappings.boost(path)),
        _ => (stats.phrase_idf(&doc_freqs), boost),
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
            boost: boost * ctx.mappings.boost(path),
            idf: stats.idf(doc_freq),
            doc_freqs: vec![doc_freq],
            slop: 0,
        }],
        minimum: 1,
        boost: 1.0,
        stats,
    })
}

/// The collection statistics text scores with: this shard's, or with `dfs_query_then_fetch` every shard's summed.
pub(super) fn stats_of(ctx: &Context<'_>, path: &str) -> Stats {
    let read = |searcher: &Searcher| {
        let stats = Stats::collect(searcher, path);
        Ok::<_, Infallible>([stats.doc_count, stats.sum_total_term_freq, 0])
    };
    let Ok([doc_count, sum_total_term_freq, _]) = ctx.counted(|| Key::Text(path.to_owned()), read);
    Stats {
        weighing: ctx.mappings.weighing(path),
        doc_count,
        sum_total_term_freq,
    }
}

/// How many documents hold `term`: on this shard, or with `dfs_query_then_fetch` on every shard.
pub(super) fn doc_freq(ctx: &Context<'_>, term: &Term) -> u64 {
    let read =
        |searcher: &Searcher| Ok::<_, Infallible>([searcher.doc_freq(term).unwrap_or(0), 0, 0]);
    let Ok([holding, ..]) = ctx.counted(|| Key::Term(term.clone()), read);
    holding
}

/// The tokens of `text` for the `text` field at `path`, with their positions: what a phrase query on it
/// searches for.
///
/// # Errors
///
/// `query_shard_exception` for an unknown `analyzer`.
pub(super) fn tokens(
    ctx: &Context<'_>,
    path: &str,
    analyzer_name: Option<&str>,
    text: &str,
    seeks: Seeks,
) -> Result<Vec<(String, u32)>, crate::error::IndexError> {
    let Some(FieldType::Text(field)) = fields::lookup(ctx.mappings, path) else {
        return Ok(Vec::new());
    };
    let analyzer = analyzer(ctx, "match_phrase_prefix", analyzer_name, field, seeks)?;
    unreadable::check(ctx, &analyzer, text)?;
    let tokens = analyzer.analyze(text).into_iter();
    Ok(tokens.map(|token| (token.text, token.position)).collect())
}

/// The `_text` term of `token` at `path`.
#[must_use]
pub fn text_term(ctx: &Context<'_>, path: &str, token: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.text, path, true);
    term.append_type_and_str(token);
    term
}

#[cfg(test)]
mod tests;
