//! One word of a `combined_fields` query in all of its fields.

use tantivy::query::EmptyQuery;

use super::shown_word;
use crate::{
    error::IndexError,
    search::{
        bm25::{Stats, combined},
        compile::{Compiled, Context},
        text::{held_by, stats_of, text_term},
    },
    similarity::{Held, Weighing},
};

/// A word in several `text` fields that count as one: Lucene's `CombinedFieldQuery`.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub word: String,
    /// The fields in order of their names, and how much the word counts in each.
    pub fields: Vec<(String, f32)>,
}

/// `word` on a shard: as rare as in the field that has it most often, in texts as long as those of all the fields
/// together, each as many times as its field weighs.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when only some of the fields that documents have, have `norms`.
pub fn compile(ctx: &Context<'_>, word: &Word) -> Result<Compiled, IndexError> {
    let mut stats = Stats {
        weighing: weighing(ctx, word)?,
        ..Stats::default()
    };
    let mut held = Held::default();
    let mut fields = Vec::with_capacity(word.fields.len());
    for (path, weight) in &word.fields {
        let own = stats_of(ctx, path);
        let term = text_term(ctx, path, &word.word);
        let of_field = held_by(ctx, path, &stats.weighing, &term);
        held.documents = held.documents.max(of_field.documents);
        held.occurrences = combined::added(held.occurrences, of_field.occurrences, *weight);
        stats.doc_count = stats.doc_count.max(own.doc_count);
        stats.add_words(own.sum_total_term_freq, *weight);
        stats.sum_doc_freq += own.sum_doc_freq;
        fields.push(combined::Field {
            path: path.clone(),
            weight: *weight,
            term,
            length: own.weighing.length,
        });
    }
    if held.documents == 0 {
        return Ok(Box::new(EmptyQuery));
    }
    held.occurrences = held.occurrences.max(1);
    Ok(Box::new(combined::CombinedQuery {
        field: ctx.schema.text,
        fields,
        idf: stats.idf(held.documents),
        held,
        stats,
        shown: shown_word(word),
    }))
}

/// Whether the lengths of the texts count, which must be the same for each field that a document has.
fn weighing(ctx: &Context<'_>, word: &Word) -> Result<Weighing, IndexError> {
    let paths = word.fields.iter().map(|(path, _)| path);
    let mut held = paths
        .filter(|path| combined::has_texts(ctx.searcher, path))
        .map(|path| ctx.mappings.has_norms(path));
    let first = held.next().unwrap_or(true);
    if held.any(|other| other != first) {
        return Err(IndexError::illegal_argument(
            "CombinedFieldQuery requires norms to be consistent across fields: some fields cannot  \
             have norms enabled, while others have norms disabled",
        ));
    }
    // Lucene asks for the similarity of a field that no index has.
    let similarity = ctx.mappings.similarities.get(None).unwrap_or_default();
    Ok(similarity.weighing(first))
}
