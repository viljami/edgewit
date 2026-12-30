//! Where a char filter's output came from: tokens keep the offsets of the text before it, as Lucene's `BaseCharFilter`
//! corrects them. Lucene counts UTF-16 units, and so do the corrections here.

use super::budget::Budget;

/// One replacement a char filter makes in its text: bytes `start..end` become `with`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub with: String,
}

/// How far the offsets of one filter's output are from those of its input: from each offset on, by its difference.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Corrections(Vec<(usize, isize)>);

impl Corrections {
    fn add(&mut self, offset: usize, difference: isize) {
        match self.0.last_mut() {
            Some(last) if last.0 == offset => last.1 = difference,
            _ => self.0.push((offset, difference)),
        }
    }

    fn correct(&self, offset: usize) -> usize {
        let after = self.0.partition_point(|(from, _)| *from <= offset);
        let difference = after.checked_sub(1).map_or(0, |at| self.0[at].1);
        offset.saturating_add_signed(difference)
    }
}

/// A text as the char filters leave it.
#[derive(Debug, Clone)]
pub struct Filtered<'a> {
    original: &'a str,
    pub text: String,
    corrections: Vec<Corrections>,
    /// What the text may still grow by.
    pub budget: Budget,
}

impl<'a> Filtered<'a> {
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        Self {
            original: text,
            text: text.to_owned(),
            corrections: Vec::new(),
            budget: Budget::default(),
        }
    }

    /// Makes the replacements `edits`, which are in the order of the text and do not overlap.
    pub fn edit(&mut self, edits: &[Edit]) {
        let mut out = String::with_capacity(self.text.len());
        let mut corrections = Corrections::default();
        // How much longer the input is than the output so far, and the length of the output, in UTF-16 units.
        let mut behind = 0_isize;
        let mut written = 0_usize;
        let mut last = 0;
        for edit in edits {
            let kept = &self.text[last..edit.start];
            out.push_str(kept);
            out.push_str(&edit.with);
            written += units(kept);
            let (before, after) = (units(&self.text[edit.start..edit.end]), units(&edit.with));
            if after < before {
                behind += (before - after).cast_signed();
                corrections.add(written + after, behind);
            }
            // The characters that the input has no place for are all at the end of what they replace.
            for extra in before..after {
                behind -= 1;
                corrections.add(written + extra, behind);
            }
            written += after;
            last = edit.end;
        }
        out.push_str(&self.text[last..]);
        self.text = out;
        self.corrections.push(corrections);
    }

    /// The byte offsets in the original text for offsets in the filtered one.
    pub fn offsets(&self) -> impl Fn(usize) -> usize + use<> {
        let filtered = unit_of_byte(&self.text);
        let original = byte_of_unit(self.original);
        let corrections = self.corrections.clone();
        move |byte| {
            let unit = corrections
                .iter()
                .rev()
                .fold(filtered[byte], |unit, by| by.correct(unit));
            original[unit.min(original.len() - 1)]
        }
    }
}

fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Counts the UTF-16 units before places of a text that are near each other.
#[derive(Debug, Default)]
pub(super) struct Counter {
    byte: usize,
    units: usize,
}

impl Counter {
    /// The unit that starts at the byte `at` of `text`.
    pub(super) fn unit(&mut self, text: &str, at: usize) -> usize {
        if at >= self.byte {
            self.units += units(&text[self.byte..at]);
        } else {
            self.units -= units(&text[at..self.byte]);
        }
        self.byte = at;
        self.units
    }
}

/// For each byte of `text`, and its end, the UTF-16 unit it belongs to.
pub(super) fn unit_of_byte(text: &str) -> Vec<usize> {
    let mut units = Vec::with_capacity(text.len() + 1);
    let mut unit = 0;
    for c in text.chars() {
        units.extend(std::iter::repeat_n(unit, c.len_utf8()));
        unit += c.len_utf16();
    }
    units.push(unit);
    units
}

/// For each UTF-16 unit of `text`, and its end, the byte its character starts at.
fn byte_of_unit(text: &str) -> Vec<usize> {
    let mut bytes = Vec::with_capacity(text.len() + 1);
    for (byte, c) in text.char_indices() {
        bytes.extend(std::iter::repeat_n(byte, c.len_utf16()));
    }
    bytes.push(text.len());
    bytes
}

#[cfg(test)]
mod tests;
