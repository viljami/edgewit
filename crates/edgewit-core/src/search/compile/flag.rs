//! The score of a match in a field of few values, of which a document has one: a boolean, or a relation.

use std::convert::Infallible;

use tantivy::{Searcher, Term};

use super::Context;
use crate::{
    mapping::words::Weighing,
    search::{
        bm25::Stats,
        column::Columns,
        fuzzy::keyword::{KeywordTerms, with_value},
        statistics::{Counts, Key},
        text::doc_freq,
    },
};

/// The documents of a shard with a boolean at `path`, the different values they hold, and the documents with `flag`.
fn flags(searcher: &Searcher, path: &str, flag: bool) -> Counts {
    let (mut with_field, mut held, mut with_value) = (0, 0, 0);
    for reader in searcher.segment_readers() {
        let Ok(columns) = Columns::open(reader, path) else {
            continue;
        };
        for doc in 0..reader.max_doc() {
            let values = columns.bools(doc);
            let [yes, no] =
                values.fold([false; 2], |[yes, no], value| [yes || value, no || !value]);
            with_field += u64::from(yes || no);
            held += u64::from(yes) + u64::from(no);
            with_value += u64::from(if flag { yes } else { no });
        }
    }
    [with_field, held, with_value]
}

/// Lucene's BM25 score of a one-term boolean match: no norms, so every document is as long as one word.
pub(super) fn score(ctx: &Context<'_>, path: &str, flag: bool) -> f32 {
    let read = |searcher: &Searcher| Ok::<_, Infallible>(flags(searcher, path, flag));
    let Ok([doc_count, sum_total_term_freq, with_value]) =
        ctx.counted(|| Key::Flag(path.to_owned(), flag), read);
    weight([doc_count, sum_total_term_freq, with_value], 1.0)
}

/// The same of a match of `term` at `path`, where each document has one text at most.
pub(super) fn of_term(ctx: &Context<'_>, path: &str, term: &Term, boost: f32) -> f32 {
    let read = |searcher: &Searcher| {
        let readers = searcher.segment_readers().iter();
        let held = readers.map(|reader| with_value(reader, path).unwrap_or(0));
        let held = held.sum();
        Ok::<_, Infallible>([held, held, 0])
    };
    let Ok([doc_count, held, _]) = ctx.counted(|| Key::Keyword(path.to_owned()), read);
    weight([doc_count, held, doc_freq(ctx, term)], boost)
}

fn weight([doc_count, sum_total_term_freq, with_value]: Counts, boost: f32) -> f32 {
    let stats = Stats {
        doc_count,
        sum_total_term_freq,
        weighing: Weighing::AnyLength,
    };
    let idf = boost * stats.idf(with_value);
    idf - idf / (1.0 + KeywordTerms::norm_inverse(stats))
}
