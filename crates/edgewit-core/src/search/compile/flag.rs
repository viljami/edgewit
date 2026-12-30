//! The score of a match in a field of few values, of which a document has one: a boolean, or a relation.

use std::convert::Infallible;

use tantivy::{Searcher, Term};

use super::Context;
use crate::{
    search::{
        bm25::Stats,
        column::Columns,
        fuzzy::keyword::with_value,
        statistics::{Counts, Key},
        text::doc_freq,
    },
    similarity::Held,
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
    weight(ctx, [doc_count, sum_total_term_freq, with_value], 1.0)
}

/// How many documents have a text in the field `path`, which is no `text`, and how many different ones each has, added up.
pub(in crate::search) fn with_texts(ctx: &Context<'_>, path: &str) -> Counts {
    let read = |searcher: &Searcher| {
        let readers = searcher.segment_readers().iter();
        let held = readers.map(|reader| with_value(reader, path).unwrap_or_default());
        let [documents, texts] = held.fold([0, 0], |[a, b], [c, d]| [a + c, b + d]);
        Ok::<_, Infallible>([documents, texts, 0])
    };
    let Ok(counts) = ctx.counted(|| Key::Keyword(path.to_owned()), read);
    counts
}

/// The same of a match of `term` at `path`, a field of whole texts.
pub(super) fn of_term(ctx: &Context<'_>, path: &str, term: &Term, boost: f32) -> f32 {
    let [doc_count, held, _] = with_texts(ctx, path);
    weight(ctx, [doc_count, held, doc_freq(ctx, term)], boost)
}

fn weight(
    ctx: &Context<'_>,
    [doc_count, sum_total_term_freq, with_value]: Counts,
    boost: f32,
) -> f32 {
    let similarity = ctx.mappings.similarities.get(None).unwrap_or_default();
    let stats = Stats {
        doc_count,
        sum_total_term_freq,
        sum_doc_freq: sum_total_term_freq,
        weighing: similarity.weighing(false),
    };
    stats.once(Held::once(with_value), boost)
}
