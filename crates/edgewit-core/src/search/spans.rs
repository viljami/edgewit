//! Phrases whose parts may be words, phrases of different lengths, or gaps, as Lucene's span queries find them: "ny" or "new
//! york", then "city" (ADR 0147). They are evaluated part by part, in one document at a time.

use std::collections::BTreeSet;

use tantivy::{Term, query::EmptyQuery};

use super::{
    bm25::spans::{Placed, SpansQuery},
    compile::{Compiled, Context, access::check_phrase, shard_error},
    limits::{max_clauses, too_many},
    places::expand,
    text::{held_by, stats_of, text_term},
};
use crate::{error::IndexError, similarity::Held};
pub use part::Part;

/// What stands at a place of a phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Word(String),
    /// A word that starts with this.
    Start {
        start: String,
        max_expansions: usize,
    },
    /// These, one right after the other.
    Near(Vec<Span>),
    /// One of these.
    Any(Vec<Span>),
    /// This many places with any word, or none.
    Gap(u32),
}

/// Documents with a span in `field`.
#[derive(Debug, Clone, PartialEq)]
pub struct Spans {
    pub field: String,
    pub span: Span,
    pub boost: f32,
}

impl Span {
    /// How many clauses Lucene counts in it.
    #[must_use]
    pub fn leaves(&self) -> usize {
        match self {
            Self::Word(_) | Self::Start { .. } | Self::Gap(_) => 1,
            Self::Near(parts) | Self::Any(parts) => parts.iter().map(Self::leaves).sum(),
        }
    }

    /// The most parts that one of its lists has.
    fn longest(&self) -> usize {
        match self {
            Self::Word(_) | Self::Start { .. } | Self::Gap(_) => 1,
            Self::Near(parts) | Self::Any(parts) => {
                let inner = parts.iter().map(Self::longest).max().unwrap_or(0);
                inner.max(parts.len())
            }
        }
    }
}

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is not indexed, or for more parts than the node allows.
pub fn compile(ctx: &Context<'_>, query: &Spans) -> Result<Compiled, IndexError> {
    let path = query.field.as_str();
    check_phrase(ctx, path, 2)?;
    if too_many(query.span.longest()) {
        return Err(shard_error(
            ctx,
            format!(
                "failed to create query: maxClauseCount is set to {}",
                max_clauses()
            ),
        ));
    }
    let part = part(ctx, path, &query.span);
    Ok(of_part(ctx, path, part, query.boost))
}

/// Documents with `part` in the field `path`, weighed by the terms in it.
#[must_use]
pub fn of_part(ctx: &Context<'_>, path: &str, part: Part<Placed>, boost: f32) -> Compiled {
    let terms: BTreeSet<&Term> = part.words().into_iter().map(|word| &word.term).collect();
    let stats = stats_of(ctx, path);
    let held = terms
        .iter()
        .map(|term| held_by(ctx, path, stats.weighing, term));
    let held: Vec<Held> = held.filter(|term| term.documents > 0).collect();
    // Without a text in the field there is nothing to weigh the spans by, when the words are from another field.
    if held.is_empty() || stats.doc_count == 0 {
        return Box::new(EmptyQuery);
    }
    Box::new(SpansQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        part,
        boost,
        idf: stats.phrase_idf(&held),
        held,
        stats,
    })
}

/// The word `text` of the field `path`, to look for.
#[must_use]
pub fn word(ctx: &Context<'_>, path: &str, text: &str) -> Part<Placed> {
    Part::Word(Placed {
        path: path.to_owned(),
        term: text_term(ctx, path, text),
    })
}

/// `span` with the terms to look for.
fn part(ctx: &Context<'_>, path: &str, span: &Span) -> Part<Placed> {
    let all = |parts: &[Span]| parts.iter().map(|span| part(ctx, path, span)).collect();
    match span {
        Span::Word(text) => word(ctx, path, text),
        Span::Start {
            start,
            max_expansions,
        } => {
            let found = expand(ctx, path, std::slice::from_ref(start), *max_expansions);
            Part::Any(found.iter().map(|text| word(ctx, path, text)).collect())
        }
        Span::Near(parts) => Part::phrase(all(parts)),
        Span::Any(parts) => Part::Any(all(parts)),
        Span::Gap(width) => Part::Gap(whole(*width)),
    }
}

/// The width of a gap.
#[must_use]
pub fn whole(width: u32) -> i32 {
    i32::try_from(width).unwrap_or(i32::MAX)
}

pub mod found;
pub mod part;

#[cfg(test)]
mod tests;
