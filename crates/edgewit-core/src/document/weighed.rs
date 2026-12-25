//! Words that a `delimited_term_freq` filter counts more than once: which fields can have them, and how many.

use std::cell::Cell;

use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{Mappings, TextField},
};

/// How often the words of a document may count together. The index holds a word as often as it counts.
const MOST: u64 = 100_000;

/// Refuses `value` for the `text` field `field` at `path` when the field keeps a place for each word that it counts, or when the
/// words of the document, which are `so_far` before it, count too often.
///
/// # Errors
///
/// Lucene's `illegal_state_exception` and `illegal_argument_exception` for the places, and Edgewit's for too many words.
pub fn check(
    mappings: &Mappings,
    path: &str,
    field: &TextField,
    value: &str,
    so_far: &Cell<u64>,
) -> Result<(), IndexError> {
    if !mappings.is_indexed(path) {
        return Ok(());
    }
    let Some((most, all)) = field.index_analyzer().frequencies(value) else {
        return Ok(());
    };
    let refused = |what: &str| {
        format!("field \"{path}\": cannot index {what} while using custom TermFrequencyAttribute")
    };
    if most > 1 {
        if !fields::is_match_only(mappings, path) && mappings.has_positions(path) {
            let why = refused("positions");
            return Err(IndexError::of(ErrorKind::IllegalStateException, why));
        }
        let kept = mappings.term_vector(path).unwrap_or_default();
        for what in ["positions", "offsets"] {
            if kept.contains(what) {
                let why = refused(&format!("term vector {what}"));
                return Err(IndexError::illegal_argument(why));
            }
        }
    }
    if !mappings.keeps_words_once(path) {
        so_far.set(so_far.get().saturating_add(all));
        if so_far.get() > MOST {
            return Err(IndexError::illegal_argument(format!(
                "too many tokens for field \"{path}\": the term frequencies of a document add up to more than {MOST}, \
                 which is more than Edgewit can hold"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
