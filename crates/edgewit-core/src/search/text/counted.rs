//! What a field and its words count: on this shard, or with `dfs_query_then_fetch` on every one.

use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{Mutex, PoisonError},
};

use tantivy::{
    DocSet, Searcher, SegmentReader, TERMINATED, Term,
    index::SegmentId,
    postings::Postings,
    schema::{Field, IndexRecordOption},
};

use super::super::{
    bm25::{Stats, object_counts},
    compile::Context,
    statistics::Key,
};
use crate::{
    similarity::{Held, Weighing},
    stop::{self, Pace},
};

/// The collection statistics text scores with: this shard's, or with `dfs_query_then_fetch` every shard's summed.
pub fn stats_of(ctx: &Context<'_>, path: &str) -> Stats {
    let weighing = ctx.mappings.weighing(path);
    let read = |searcher: &Searcher| {
        let mut stats = Stats::collect(searcher, path);
        if ctx.nesting.counts_objects() {
            stats.doc_count = object_counts::with_text(searcher, path).unwrap_or(stats.doc_count);
        }
        let different = if weighing.formula.is_scripted() {
            different(searcher, ctx.schema.text, path)
        } else {
            0
        };
        Ok::<_, Infallible>([stats.doc_count, stats.sum_total_term_freq, different])
    };
    let Ok([doc_count, sum_total_term_freq, sum_doc_freq]) =
        ctx.counted(|| Key::Text(path.to_owned()), read);
    Stats {
        doc_count,
        sum_doc_freq,
        sum_total_term_freq,
        weighing,
    }
}

/// How many different words the documents have in the text field at `path`, added up; a segment counts them once.
fn different(searcher: &Searcher, field: Field, path: &str) -> u64 {
    static COUNTED: Mutex<BTreeMap<(SegmentId, String), u64>> = Mutex::new(BTreeMap::new());
    let counted = || COUNTED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = 0;
    for reader in searcher.segment_readers() {
        let key = (reader.segment_id(), path.to_owned());
        let known = counted().get(&key).copied();
        all += known.unwrap_or_else(|| {
            let found = different_in(reader, field, path).unwrap_or(0);
            let mut counted = counted();
            // Segments that were merged leave theirs behind.
            if counted.len() >= 4096 {
                counted.clear();
            }
            // What a search without time counted may lack some.
            if !stop::late() {
                counted.insert(key, found);
            }
            found
        });
    }
    all
}

fn different_in(reader: &SegmentReader, field: Field, path: &str) -> tantivy::Result<u64> {
    let mut first = Term::from_field_json_path(field, path, true);
    first.append_type_and_str("");
    let first = first.serialized_value_bytes();
    let index = reader.inverted_index(field)?;
    let mut stream = index.terms().range().ge(first).into_stream()?;
    let (mut sum, mut pace) = (0, Pace::default());
    while !pace.late() && stream.advance() && stream.key().starts_with(first) {
        sum += u64::from(stream.value().doc_freq);
    }
    Ok(sum)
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
pub fn held_by(ctx: &Context<'_>, path: &str, weighing: &Weighing, term: &Term) -> Held {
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
