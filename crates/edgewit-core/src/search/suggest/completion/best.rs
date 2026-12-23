//! The best texts found on a shard: one for each document, and with `skip_duplicates` each text once.

use std::{cmp::Ordering, collections::BinaryHeap, collections::HashSet};

use super::Found;

/// How many more texts are kept than asked for, since documents have several.
const SPARE: usize = 4;
/// How much more a second scan keeps when the first one kept too few.
const WIDER: usize = 16;

/// The texts that come first of those added.
pub struct Best {
    /// How many are asked for.
    want: usize,
    each_text_once: bool,
    /// How many are kept.
    room: usize,
    /// The last one is on top.
    kept: BinaryHeap<Place>,
    /// Whether one was left out.
    full: bool,
}

/// A text by its place: a higher score first, then the text, then its document.
struct Place(Found);

impl Best {
    pub fn new(want: usize, each_text_once: bool) -> Self {
        Self {
            want,
            each_text_once,
            room: want.saturating_mul(SPARE),
            kept: BinaryHeap::new(),
            full: false,
        }
    }

    /// Whether a text of this score may be one of the best.
    pub fn takes(&self, score: f32, text: &str) -> bool {
        match self.kept.peek() {
            Some(Place(last)) if self.kept.len() >= self.room => {
                compare((score, text), (last.score, &last.text)).is_le()
            }
            _ => true,
        }
    }

    /// Adds `found`; `false` when all the kept ones come before it.
    pub fn add(&mut self, found: Found) -> bool {
        let place = Place(found);
        if self.kept.len() < self.room {
            self.kept.push(place);
            return true;
        }
        self.full = true;
        match self.kept.peek_mut() {
            Some(mut last) if place < *last => {
                *last = place;
                true
            }
            _ => false,
        }
    }

    /// Says that a text was left out that [`Self::takes`] did not take.
    pub fn leave_out(&mut self) {
        self.full = true;
    }

    /// The best in order, or what to add all texts to again: one that keeps more, when too few of the kept ones are left.
    ///
    /// # Errors
    ///
    /// The wider one.
    pub fn done(self) -> Result<Vec<Found>, Self> {
        let (mut documents, mut texts) = (HashSet::new(), HashSet::new());
        let mut best = Vec::new();
        for Place(found) in self.kept.into_sorted_vec() {
            if best.len() == self.want {
                break;
            }
            if documents.contains(&found.global)
                || self.each_text_once && texts.contains(&found.text)
            {
                continue;
            }
            documents.insert(found.global);
            texts.insert(found.text.clone());
            best.push(found);
        }
        if best.len() < self.want && self.full {
            return Err(Self {
                room: self.room.saturating_mul(WIDER),
                kept: BinaryHeap::new(),
                full: false,
                ..self
            });
        }
        Ok(best)
    }
}

/// The order of two texts with their scores. As in OpenSearch, texts are compared by their UTF-16 units.
fn compare((score, text): (f32, &str), (other, than): (f32, &str)) -> Ordering {
    let texts = || text.encode_utf16().cmp(than.encode_utf16());
    other.total_cmp(&score).then_with(texts)
}

impl Ord for Place {
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b) = (&self.0, &other.0);
        compare((a.score, &a.text), (b.score, &b.text)).then(a.global.cmp(&b.global))
    }
}

impl PartialOrd for Place {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Place {}

#[cfg(test)]
mod tests;
