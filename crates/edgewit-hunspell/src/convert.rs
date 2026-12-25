//! `ICONV` and `OCONV`: texts that are replaced in a word before it is looked up, and in a stem that is found.

use std::collections::BTreeMap;

use crate::{case::units, error::Error, lines::Lines};

/// What is replaced with what.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conversions {
    table: BTreeMap<Vec<u16>, Vec<u16>>,
    longest: usize,
}

impl Conversions {
    pub fn read(lines: &mut Lines<'_>, count: i32) -> Result<Self, Error> {
        let mut table = BTreeMap::new();
        for rule in lines.rules(count, 3, 3)? {
            if table.insert(units(rule[1]), units(rule[2])).is_some() {
                return Err(Error::new(format!(
                    "duplicate mapping specified for: {}",
                    rule[1]
                )));
            }
        }
        let longest = table.keys().map(Vec::len).max().unwrap_or(0);
        Ok(Self { table, longest })
    }

    /// The most letters that a text of `length` can have afterwards.
    pub fn most(&self, length: usize) -> usize {
        let most = self.table.values().map(Vec::len).max().unwrap_or(0);
        length.saturating_mul(most.max(1))
    }

    /// Replaces the longest text that begins at each letter.
    pub fn apply(&self, word: &[u16]) -> Vec<u16> {
        let mut converted = Vec::with_capacity(word.len());
        let mut rest = word;
        while let Some(first) = rest.first() {
            let most = self.longest.min(rest.len());
            let found = (1..=most)
                .rev()
                .find_map(|length| Some((length, self.table.get(&rest[..length])?)));
            let taken = if let Some((length, with)) = found {
                converted.extend(with);
                length
            } else {
                converted.push(*first);
                1
            };
            rest = &rest[taken..];
        }
        converted
    }
}
