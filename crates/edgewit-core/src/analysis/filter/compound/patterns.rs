//! Where a word can be hyphenated: patterns in the XML of Apache FOP, after Lucene 10.6's `HyphenationTree`. Under the Apache
//! licence 2.0, copyright The Apache Software Foundation. Lengths and places are in UTF-16 units.

mod reader;

use std::collections::HashMap;

/// The units at a word's start and end in a pattern.
const EDGE: u16 = b'.' as u16;

/// Patterns such as `.ab3c`: after `ab` at the start of a word and before `c`, a hyphen counts 3. The highest count at a place
/// is what it has, and an odd one is a hyphen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patterns {
    /// The letters that words may have, each with the one that patterns have for it.
    letters: HashMap<u16, u16>,
    counts: HashMap<Vec<u16>, Vec<u8>>,
    /// The most letters of a pattern.
    longest: usize,
    /// Words that no pattern is for, with the lengths of their parts.
    exceptions: HashMap<Vec<u16>, Vec<usize>>,
}

impl Patterns {
    /// The places in `word` where a part can start or end, with its own start and end; `None` for a word without a hyphen, or
    /// with another letter in it.
    ///
    /// Other letters before the first one shift the places, but not the last, as in Lucene.
    pub fn places(&self, word: &[u16]) -> Option<Vec<usize>> {
        let known = |unit: &u16| self.letters.get(unit).copied();
        let shift = word.iter().position(|unit| known(unit).is_some())?;
        let end = word[shift..]
            .iter()
            .position(|unit| known(unit).is_none())
            .map_or(word.len(), |length| shift + length);
        if word[end..].iter().any(|unit| known(unit).is_some()) {
            return None;
        }
        let letters: Vec<u16> = word[shift..end].iter().filter_map(known).collect();
        let last = letters.len();
        let mut places = vec![0];
        if let Some(parts) = self.exceptions.get(&letters) {
            let ends = parts.iter().scan(0, |end, part| {
                *end += part;
                Some(*end)
            });
            places.extend(ends.filter(|end| (1..last.saturating_sub(1)).contains(end)));
        } else {
            let counts = self.counts(&letters);
            places.extend((1..last).filter(|at| counts[at + 1] % 2 == 1));
        }
        if places.len() == 1 {
            return None;
        }
        for place in &mut places[1..] {
            *place += shift;
        }
        places.push(last);
        Some(places)
    }

    /// The count before each letter of `word`, with its edges.
    fn counts(&self, word: &[u16]) -> Vec<u8> {
        let word = [&[EDGE], word, &[EDGE]].concat();
        let mut highest = vec![0; word.len() + 1];
        for start in 0..word.len() {
            let longest = self.longest.min(word.len() - start);
            for length in 1..=longest {
                let Some(counts) = self.counts.get(&word[start..start + length]) else {
                    continue;
                };
                for (count, highest) in counts.iter().zip(&mut highest[start..]) {
                    *highest = (*highest).max(*count);
                }
            }
        }
        highest
    }
}
