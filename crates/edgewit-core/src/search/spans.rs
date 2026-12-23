//! Phrases whose parts may be words, phrases of different lengths, or gaps, as Lucene's span queries find them: "ny" or "new
//! york", then "city" (ADR 0147). They are evaluated part by part, in one document at a time.

use std::collections::BTreeSet;

use tantivy::query::EmptyQuery;

use super::{
    bm25::spans::{Part, SpansQuery},
    compile::{Compiled, Context, access::check_phrase, shard_error},
    limits::{max_clauses, too_many},
    places::expand,
    text::{doc_freq, stats_of, text_term},
};
use crate::error::IndexError;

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
    let mut words = BTreeSet::new();
    let part = part(ctx, path, &query.span, &mut words);
    let stats = stats_of(ctx, path);
    let mut doc_freqs: Vec<u64> = words
        .iter()
        .map(|word| doc_freq(ctx, &text_term(ctx, path, word)))
        .collect();
    doc_freqs.retain(|doc_freq| *doc_freq > 0);
    if doc_freqs.is_empty() {
        return Ok(Box::new(EmptyQuery));
    }
    Ok(Box::new(SpansQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        part,
        boost: query.boost,
        idf: stats.phrase_idf(&doc_freqs),
        doc_freqs,
        stats,
    }))
}

/// `span` with the terms to look for, whose words are added to `words`.
fn part(ctx: &Context<'_>, path: &str, span: &Span, words: &mut BTreeSet<String>) -> Part {
    match span {
        Span::Word(word) => {
            words.insert(word.clone());
            Part::Word(text_term(ctx, path, word))
        }
        Span::Start {
            start,
            max_expansions,
        } => {
            let found = expand(ctx, path, std::slice::from_ref(start), *max_expansions);
            let found = found.into_iter().map(|word| {
                let part = Part::Word(text_term(ctx, path, &word));
                words.insert(word);
                part
            });
            Part::Any(found.collect())
        }
        Span::Near(parts) => Part::Near(
            parts
                .iter()
                .map(|span| part(ctx, path, span, words))
                .collect(),
        ),
        Span::Any(parts) => Part::Any(
            parts
                .iter()
                .map(|span| part(ctx, path, span, words))
                .collect(),
        ),
        Span::Gap(width) => Part::Gap(*width),
    }
}

/// What a span is found with: nothing for a score, the words themselves to mark them.
pub trait Marks: Clone {
    fn add(&mut self, other: &Self);
}

impl Marks for () {
    fn add(&mut self, (): &Self) {}
}

impl Marks for Vec<usize> {
    fn add(&mut self, other: &Self) {
        self.extend(other);
    }
}

/// Where a span is in a document: from the position of its first word to the one after its last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found<M> {
    pub start: u32,
    pub end: u32,
    pub marks: M,
}

/// A part of a phrase: where it is, by start and then by end, or a gap.
pub enum Of<M> {
    Found(Vec<Found<M>>),
    Gap(u32),
}

/// Where one of `parts` is.
#[must_use]
pub fn any<M: Marks>(parts: Vec<Vec<Found<M>>>) -> Vec<Found<M>> {
    let mut found: Vec<Found<M>> = parts.into_iter().flatten().collect();
    found.sort_by_key(|found| (found.start, found.end));
    found
}

/// Where `parts` are one right after the other, as Lucene's `NearSpansOrdered` finds them: from each place of the first
/// part, each next one moves on to its nearest place, and never back.
#[must_use]
pub fn near<M: Marks + Default>(parts: &[Of<M>]) -> Vec<Found<M>> {
    let Some((first, rest)) = parts.split_first() else {
        return Vec::new();
    };
    let starts = match (first, rest.first()) {
        (Of::Found(found), _) => found.clone(),
        // A gap may be anywhere: it counts where the next part is right after it.
        (Of::Gap(width), Some(Of::Found(next))) => {
            let mut starts: Vec<Found<M>> = next
                .iter()
                .filter_map(|next| next.start.checked_sub(*width))
                .map(|start| Found {
                    start,
                    end: start + width,
                    marks: M::default(),
                })
                .collect();
            starts.dedup_by_key(|found| found.start);
            starts
        }
        (Of::Gap(_), _) => Vec::new(),
    };
    let mut at = vec![0; rest.len()];
    let mut all = Vec::new();
    'starts: for mut found in starts {
        let mut apart = false;
        for (part, at) in rest.iter().zip(&mut at) {
            match part {
                Of::Gap(width) => found.end = found.end.saturating_add(*width),
                Of::Found(places) => {
                    while places.get(*at).is_some_and(|next| next.start < found.end) {
                        *at += 1;
                    }
                    let Some(next) = places.get(*at) else {
                        break 'starts;
                    };
                    apart |= next.start > found.end;
                    found.end = next.end;
                    if !apart {
                        found.marks.add(&next.marks);
                    }
                }
            }
        }
        if !apart {
            all.push(found);
        }
    }
    all
}

#[cfg(test)]
mod tests;
