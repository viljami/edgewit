//! The texts of a segment's ordinals, which the keys of buckets are made of.

use std::{collections::HashMap, sync::Arc};

use tantivy::{DocId, columnar::StrColumn};

use crate::{aggs::values::Val, breaker, stop::Pace};

/// All texts are read once one in so many of them has been asked for. A text read alone takes about as long as 50 in a
/// row, but those that no bucket needs take memory.
const PART: usize = 8;
/// Reading one text alone takes about as long as reading so many in a row.
const ALONE: usize = 50;
/// The texts of a column with more of them are read as documents have them, and not kept for the next document.
const KEPT: usize = 1 << 20;

#[derive(Debug, Default)]
pub(super) struct Texts {
    /// Those asked for so far.
    some: HashMap<u64, Arc<str>>,
    /// Every one, by its ordinal; empty until then.
    all: Vec<Arc<str>>,
    /// Whether reading them all failed.
    is_partial: bool,
}

impl Texts {
    /// Replaces `values` with the texts of `doc`, each once and in order. False when the column has too many to keep.
    pub(super) fn read(&mut self, column: &StrColumn, doc: DocId, values: &mut Vec<Val>) -> bool {
        if column.num_terms() > KEPT {
            return false;
        }
        let mut ords: Vec<u64> = column.term_ords(doc).collect();
        ords.sort_unstable();
        ords.dedup();
        values.clear();
        values.extend(ords.into_iter().map(|ord| Val::Text(self.get(column, ord))));
        true
    }

    /// The text of the ordinal `ord` of `column`.
    pub(super) fn get(&mut self, column: &StrColumn, ord: u64) -> Arc<str> {
        let place = usize::try_from(ord).unwrap_or(usize::MAX);
        if let Some(text) = self.all.get(place).or_else(|| self.some.get(&ord)) {
            return Arc::clone(text);
        }
        if self.some.len() > column.num_terms() / PART && !self.is_partial {
            self.all = every(column).unwrap_or_default();
            self.is_partial = self.all.is_empty();
            if let Some(text) = self.all.get(place) {
                self.some = HashMap::new();
                return Arc::clone(text);
            }
        }
        let mut text = String::new();
        // A text that cannot be read is empty.
        let _ = column.ord_to_str(ord, &mut text);
        let text: Arc<str> = text.into();
        self.some.insert(ord, Arc::clone(&text));
        text
    }
}

/// Gives `take` the text of each ordinal that `counts` has a count for, with the count, in order.
pub fn each(column: &StrColumn, counts: &[u32], mut take: impl FnMut(&str, u32)) {
    if counts.is_empty() {
        return;
    }
    let counted = counts.iter().filter(|count| **count > 0).count();
    if counted < counts.len() / ALONE {
        let mut text = String::new();
        for (ord, count) in (0..).zip(counts) {
            if *count > 0 {
                text.clear();
                // A text that cannot be read is empty.
                let _ = column.ord_to_str(ord, &mut text);
                take(&text, *count);
            }
        }
        return;
    }
    let Ok(mut stream) = column.dictionary().stream() else {
        return;
    };
    for count in counts {
        if !stream.advance() {
            return;
        }
        if *count > 0 {
            take(
                std::str::from_utf8(stream.key()).unwrap_or_default(),
                *count,
            );
        }
    }
}

/// Every text of `column`, or none when the search has no time left or the column cannot be read.
fn every(column: &StrColumn) -> Option<Vec<Arc<str>>> {
    let mut texts = Vec::with_capacity(column.num_terms());
    let mut stream = column.dictionary().stream().ok()?;
    let mut pace = Pace::default();
    while stream.advance() {
        if pace.late() {
            return None;
        }
        let text = std::str::from_utf8(stream.key()).ok()?;
        breaker::grew(size_of::<Arc<str>>() + text.len());
        texts.push(text.into());
    }
    Some(texts)
}
