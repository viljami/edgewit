//! Java's replacement text: `$1` and `${name}` are groups, `\$` is a dollar sign.

use fancy_regex::{Captures, Regex};

use super::JavaRegex;
use crate::error::IndexError;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Group(usize),
}

/// What takes the place of a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement(Vec<Part>);

impl Replacement {
    /// Reads `text` for the matches of `regex`.
    ///
    /// # Errors
    ///
    /// Java's messages for a group that `regex` lacks, or a replacement that ends in a `\`.
    pub fn new(text: &str, regex: &Regex) -> Result<Self, IndexError> {
        let mut parts = Vec::new();
        let mut plain = String::new();
        let mut rest = text;
        while let Some(at) = rest.find(['\\', '$']) {
            plain.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            if rest[at..].starts_with('\\') {
                let escaped = after.chars().next().ok_or_else(|| {
                    IndexError::illegal_argument("character to be escaped is missing")
                })?;
                plain.push(escaped);
                rest = &after[escaped.len_utf8()..];
                continue;
            }
            parts.push(Part::Text(std::mem::take(&mut plain)));
            let (group, after) = group(after, regex)?;
            parts.push(Part::Group(group));
            rest = after;
        }
        plain.push_str(rest);
        parts.push(Part::Text(plain));
        Ok(Self(parts))
    }

    /// The most bytes that the matches of `regex` in a text of `bytes` can become, with the rest of the text.
    #[must_use]
    pub fn longest(&self, regex: &JavaRegex, bytes: usize) -> usize {
        let (mut plain, mut groups) = (0, 0_usize);
        for part in &self.0 {
            match part {
                Part::Text(text) => plain += text.len(),
                Part::Group(_) => groups += 1,
            }
        }
        // There can be a match at every place, and all of the text in each of its groups.
        let places = bytes.saturating_add(1);
        let copies = if regex.looks_around() { places } else { 1 };
        bytes
            .saturating_mul(groups.saturating_mul(copies).saturating_add(1))
            .saturating_add(places.saturating_mul(plain))
    }

    /// Writes the replacement for the match `captures`.
    pub fn write(&self, captures: &Captures<'_, str>, out: &mut String) {
        for part in &self.0 {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Group(group) => {
                    out.push_str(captures.get(*group).map_or("", |found| found.as_str()));
                }
            }
        }
    }
}

/// The group that `text` names after a `$`, and what follows the name.
fn group<'a>(text: &'a str, regex: &Regex) -> Result<(usize, &'a str), IndexError> {
    if let Some((name, after)) = text.strip_prefix('{').and_then(|name| name.split_once('}')) {
        let group = regex
            .capture_names()
            .position(|known| known == Some(name))
            .ok_or_else(|| {
                IndexError::illegal_argument(format!("No group with name {{{name}}}"))
            })?;
        return Ok((group, after));
    }
    let mut digits = text.chars().map_while(|c| c.to_digit(10));
    let first = digits
        .next()
        .ok_or_else(|| IndexError::illegal_argument("Illegal group reference"))?;
    let (mut group, mut length) = (first as usize, 1);
    if group >= regex.captures_len() {
        return Err(IndexError::illegal_argument(format!("No group {group}")));
    }
    // Java takes more digits while they still name a group.
    for digit in digits {
        let longer = group * 10 + digit as usize;
        if longer >= regex.captures_len() {
            break;
        }
        (group, length) = (longer, length + 1);
    }
    Ok((group, &text[length..]))
}

#[cfg(test)]
mod tests;
