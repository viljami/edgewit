//! The tables of the scanners that `JFlex` generated for Lucene 10.6: under the Apache licence 2.0, copyright The Apache
//! Software Foundation. `tables/extract.py` made the files from Lucene's source code, and says what is in them.

use std::{io::Read, sync::LazyLock};

use flate2::read::ZlibDecoder;

/// The state that a scanner starts in.
pub const START: u16 = 0;
/// No state.
pub const NONE: u16 = u16::MAX;

/// `StandardTokenizerImpl`.
pub static STANDARD: LazyLock<Tables> =
    LazyLock::new(|| Tables::read(include_bytes!("tables/standard.bin")).unwrap_or_default());
/// `ClassicTokenizerImpl`.
pub static CLASSIC: LazyLock<Tables> =
    LazyLock::new(|| Tables::read(include_bytes!("tables/classic.bin")).unwrap_or_default());
/// `UAX29URLEmailTokenizerImpl`.
pub static UAX_URL_EMAIL: LazyLock<Tables> =
    LazyLock::new(|| Tables::read(include_bytes!("tables/uax_url_email.bin")).unwrap_or_default());

/// The states of a scanner, and where each character leads.
#[derive(Debug, Default)]
pub struct Tables {
    /// The first character of each range of characters that lead to the same state, and their class.
    ranges: Vec<(u32, u8)>,
    /// The class of each character of the Basic Multilingual Plane, which most texts stay in.
    basic: Vec<u8>,
    classes: usize,
    actions: Vec<u16>,
    next: Vec<u16>,
}

impl Tables {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut raw = Vec::new();
        ZlibDecoder::new(bytes).read_to_end(&mut raw).ok()?;
        let (pairs, _) = raw.as_chunks::<2>();
        let mut numbers = pairs.iter().map(|pair| u16::from_le_bytes(*pair));
        let states = usize::from(numbers.next()?);
        let classes = usize::from(numbers.next()?);
        let ranges = (0..numbers.next()?).map(|_| {
            let (low, high) = (numbers.next()?, numbers.next()?);
            Some((
                u32::from(high) << 16 | u32::from(low),
                u8::try_from(numbers.next()?).ok()?,
            ))
        });
        let mut tables = Self {
            ranges: ranges.collect::<Option<_>>()?,
            basic: Vec::new(),
            classes,
            actions: numbers.by_ref().take(states).collect(),
            next: numbers.collect(),
        };
        let basic = (0..=u16::MAX).map(|c| tables.class_in_ranges(u32::from(c)));
        tables.basic = basic.collect();
        Some(tables)
    }

    pub fn class(&self, c: char) -> u8 {
        let basic = u16::try_from(c).ok();
        basic
            .and_then(|c| self.basic.get(usize::from(c)).copied())
            .unwrap_or_else(|| self.class_in_ranges(u32::from(c)))
    }

    fn class_in_ranges(&self, c: u32) -> u8 {
        let after = self.ranges.partition_point(|(first, _)| *first <= c);
        self.ranges[..after].last().map_or(0, |(_, class)| *class)
    }

    /// What to do with the token that ends in `state`; 0 when none may.
    pub fn action(&self, state: u16) -> u16 {
        self.actions
            .get(usize::from(state))
            .copied()
            .unwrap_or_default()
    }

    /// The state after `state` and a character of the class `class`, or [`NONE`].
    pub fn next(&self, state: u16, class: u8) -> u16 {
        let at = usize::from(state) * self.classes + usize::from(class);
        self.next.get(at).copied().unwrap_or(NONE)
    }
}

#[cfg(test)]
mod tests;
