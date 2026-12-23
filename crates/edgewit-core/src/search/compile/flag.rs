//! The score of a boolean match.

use std::convert::Infallible;

use tantivy::Searcher;

use super::Context;
use crate::{
    mapping::words::Weighing,
    search::{
        bm25::Stats,
        column::Columns,
        fuzzy::keyword::KeywordTerms,
        statistics::{Counts, Key},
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
    let stats = Stats {
        doc_count,
        sum_total_term_freq,
        weighing: Weighing::AnyLength,
    };
    let idf = stats.idf(with_value);
    idf - idf / (1.0 + KeywordTerms::norm_inverse(stats))
}
