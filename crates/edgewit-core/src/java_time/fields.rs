//! What a text gave so far, by the letters of a pattern.

use crate::aggs::zone::Zone;

/// The letters whose values a text can give. `x` is the week's year, `n` the nanosecond of the second, `a` the half of
/// the day and `E` the weekday from Monday, 1; `e` counts it from the first day of a week.
const LETTERS: &str = "GuyQMdDEeWFgxwHkKhamsnAN";

/// The fields a text gave.
#[derive(Debug, Clone, Default)]
pub(super) struct Fields {
    values: [Option<i64>; LETTERS.len()],
    pub zone: Option<Zone>,
    /// What a pattern's `Z`, `X`, `x` or `O` read, in milliseconds. A zone counts before it.
    pub offset: Option<i64>,
}

impl Fields {
    fn at(field: char) -> usize {
        LETTERS.find(field).unwrap_or_default()
    }

    pub fn get(&self, field: char) -> Option<i64> {
        self.values[Self::at(field)]
    }

    pub fn put(&mut self, field: char, value: i64) {
        self.values[Self::at(field)] = Some(value);
    }

    pub fn take(&mut self, field: char) -> Option<i64> {
        self.values[Self::at(field)].take()
    }

    pub fn take_all<const N: usize>(&mut self, fields: [char; N]) {
        for field in fields {
            self.take(field);
        }
    }

    /// Gives `field` its `value`, `None` when it has another one.
    pub fn agree_on(&mut self, field: char, value: i64) -> Option<()> {
        let old = self.values[Self::at(field)].replace(value);
        old.is_none_or(|old| old == value).then_some(())
    }
}
