//! The texts of a segment's ordinals, which the keys of buckets are made of.

use std::{collections::HashMap, sync::Arc};

use tantivy::columnar::StrColumn;

use crate::{breaker, stop::Pace};

/// All texts are read once one in so many of them has been asked for. A text read alone takes about as long as 50 in a
/// row, but those that no bucket needs take memory.
const PART: usize = 8;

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
