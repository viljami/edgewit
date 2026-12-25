//! Words and their places in a list, in little memory: the letters of all words in one text, and a hash table of numbers.

use std::ops::Range;

use crate::error::Error;

/// An empty slot of the hash table.
const EMPTY: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// The letters of the words, one word after the other.
    letters: Vec<u16>,
    entries: Vec<Entry>,
    /// The numbers of entries, each in the first free slot from its hash on. At most half are taken.
    slots: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    /// Where the letters of the word begin and end.
    letters: (u32, u32),
    /// Its places in the list.
    places: (u32, u32),
}

impl Table {
    /// A table for up to `words` words.
    pub fn with_capacity(words: usize) -> Self {
        Self {
            letters: Vec::new(),
            entries: Vec::with_capacity(words),
            slots: vec![EMPTY; (words * 2).next_power_of_two()],
        }
    }

    /// Adds `word`, which the table does not have.
    pub fn insert(&mut self, word: &[u16], places: Range<usize>) -> Result<(), Error> {
        let start = self.letters.len();
        self.letters.extend(word);
        let entry = Entry {
            letters: (small(start)?, small(self.letters.len())?),
            places: (small(places.start)?, small(places.end)?),
        };
        let number = small(self.entries.len())?;
        self.entries.push(entry);
        let slot = self
            .slots_from(word)
            .find(|slot| self.slots[*slot] == EMPTY);
        if let Some(slot) = slot {
            self.slots[slot] = number;
        }
        Ok(())
    }

    pub fn find(&self, word: &[u16]) -> Option<Range<usize>> {
        self.slots_from(word)
            .map(|slot| self.slots[slot])
            .take_while(|number| *number != EMPTY)
            .filter_map(|number| self.entries.get(large(number)))
            .find(|entry| self.letters[range(entry.letters)] == *word)
            .map(|entry| range(entry.places))
    }

    /// The slots in which `word` can be, from the one of its hash around to the one before.
    fn slots_from(&self, word: &[u16]) -> impl Iterator<Item = usize> + use<> {
        let mask = self.slots.len() - 1;
        let hash = word.iter().fold(0_u32, |hash, unit| {
            (hash.rotate_left(5) ^ u32::from(*unit)).wrapping_mul(0x9E37_79B9)
        });
        let first = large(hash ^ (hash >> 15));
        (0..=mask).map(move |step| (first + step) & mask)
    }
}

fn small(number: usize) -> Result<u32, Error> {
    u32::try_from(number).map_err(|_| Error::new("The dictionary has too many words"))
}

fn large(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

fn range((start, end): (u32, u32)) -> Range<usize> {
    large(start)..large(end)
}
