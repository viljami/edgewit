//! What a field and its words count: on this shard, or with `dfs_query_then_fetch` on every one.

use std::convert::Infallible;

use tantivy::{DocSet, Searcher, TERMINATED, Term, postings::Postings, schema::IndexRecordOption};

use super::super::{
    bm25::{Stats, object_counts},
    compile::Context,
    statistics::Key,
};
use crate::{
    similarity::{Held, Weighing},
    stop::Pace,
};

/// The collection statistics text scores with: this shard's, or with `dfs_query_then_fetch` every shard's summed.
pub fn stats_of(ctx: &Context<'_>, path: &str) -> Stats {
    let read = |searcher: &Searcher| {
        let mut stats = Stats::collect(searcher, path);
        if ctx.nesting.counts_objects() {
            stats.doc_count = object_counts::with_text(searcher, path).unwrap_or(stats.doc_count);
        }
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
pub fn doc_freq(ctx: &Context<'_>, term: &Term) -> u64 {
    let read =
        |searcher: &Searcher| Ok::<_, Infallible>([searcher.doc_freq(term).unwrap_or(0), 0, 0]);
    let Ok([holding, ..]) = ctx.counted(|| Key::Term(term.clone()), read);
    holding
}

/// How often the field at `path`, which is weighed by `weighing`, has `term`: on this shard, or with
/// `dfs_query_then_fetch` on every shard.
pub fn held_by(ctx: &Context<'_>, path: &str, weighing: Weighing, term: &Term) -> Held {
    let documents = if ctx.nesting.counts_objects() {
        let read = |searcher: &Searcher| {
            Ok::<_, Infallible>([object_counts::holding(searcher, path, term), 0, 0])
        };
        let Ok([holding, ..]) = ctx.counted(|| Key::Term(term.clone()), read);
        holding
    } else {
        doc_freq(ctx, term)
    };
    if !weighing.formula.counts_occurrences() {
        return Held {
            documents,
            occurrences: 0,
        };
    }
    Held {
        documents,
        occurrences: total_freq(ctx, term),
    }
}

/// How often the documents have `term`: on this shard, or with `dfs_query_then_fetch` on every shard.
pub fn total_freq(ctx: &Context<'_>, term: &Term) -> u64 {
    let read =
        |searcher: &Searcher| Ok::<_, Infallible>([occurrences(searcher, term).unwrap_or(0), 0, 0]);
    let Ok([occurrences, ..]) = ctx.counted(|| Key::Occurrences(term.clone()), read);
    occurrences
}

/// How often the documents of a shard have `term`, deleted ones included.
fn occurrences(searcher: &Searcher, term: &Term) -> tantivy::Result<u64> {
    let mut sum = 0;
    let mut pace = Pace::default();
    for reader in searcher.segment_readers() {
        let index = reader.inverted_index(term.field())?;
        let Some(mut postings) = index.read_postings(term, IndexRecordOption::WithFreqs)? else {
            continue;
        };
        while postings.doc() != TERMINATED && !pace.late() {
            sum += u64::from(postings.term_freq());
            postings.advance();
        }
    }
    Ok(sum)
}
