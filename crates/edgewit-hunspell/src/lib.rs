//! Hunspell dictionaries: an affix file with the endings and beginnings that words of a language take, and word lists
//! with those that each word takes. [`Dictionary::stems`] takes them off a word again, as Lucene 10.6's
//! `HunspellStemFilter` does, which this is a port of. Checking and suggesting spellings is not here.
//!
//! Letters are UTF-16 units, as in Lucene: the conditions of an affix count them.
#![forbid(unsafe_code)]

mod affixes;
mod case;
mod condition;
mod convert;
mod encoding;
mod error;
mod flags;
mod lines;
mod sharp;
mod stem;
mod words;

pub use error::Error;

use affixes::Affixes;
use words::Words;

/// A dictionary in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dictionary {
    affixes: Affixes,
    words: Words,
}

impl Dictionary {
    /// Reads an `.aff` file and the `.dic` files that belong to it. With `ignore_case` the words are in lower case, and
    /// so are those that are looked up.
    ///
    /// # Errors
    ///
    /// When a file is not as Hunspell describes it, for the reasons that Lucene has.
    pub fn read(affixes: &[u8], words: &[Vec<u8>], ignore_case: bool) -> Result<Self, Error> {
        let mut affixes = Affixes::read(affixes, ignore_case)?;
        let words = Words::read(words, &mut affixes)?;
        Ok(Self { affixes, words })
    }

    /// The most bytes that a stem can have.
    #[must_use]
    pub fn longest_stem(&self) -> usize {
        let longest = self.words.longest;
        let output = self.affixes.directives.output.as_ref();
        let written = output.map_or(longest, |output| output.most(longest));
        written.saturating_mul(3)
    }
}

#[cfg(test)]
mod tests;
