//! What stands in a line where its pattern varies.

use std::ops::Range;

use serde_json::{Map, Value};

/// How the places that vary are written in a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// `<*>` or `<*IP*>`.
    Star,
    /// `<token1>`.
    Number,
}

impl Mark {
    /// The first of these in `text` from the byte `from` on.
    fn find(self, text: &str, from: usize) -> Option<Range<usize>> {
        let start = match self {
            Self::Star => "<*",
            Self::Number => "<token",
        };
        let mut at = from;
        while let Some(found) = text[at..].find(start) {
            let from = at + found;
            let inner = &text[from + start.len()..];
            let end = inner.find('>')?;
            let is_whole = match self {
                Self::Star => true,
                Self::Number => end > 0 && inner[..end].bytes().all(|sign| sign.is_ascii_digit()),
            };
            if is_whole {
                return Some(from..from + start.len() + end + 1);
            }
            at = from + 1;
        }
        None
    }
}

/// A pattern in its parts: texts, and between them places that vary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts<'a>(Vec<Option<&'a str>>);

impl<'a> Parts<'a> {
    pub fn read(pattern: &'a str, mark: Mark) -> Self {
        let mut parts = Vec::new();
        let mut at = 0;
        while let Some(found) = mark.find(pattern, at) {
            if found.start > at {
                parts.push(Some(&pattern[at..found.start]));
            }
            parts.push(None);
            at = found.end;
        }
        if at < pattern.len() {
            parts.push(Some(&pattern[at..]));
        }
        Self(parts)
    }

    /// The pattern with `<token1>`, `<token2>` and so on.
    pub fn numbered(&self) -> String {
        let mut count = 0;
        let shown = self.0.iter().map(|part| {
            part.map_or_else(
                || {
                    count += 1;
                    format!("<token{count}>")
                },
                str::to_owned,
            )
        });
        shown.collect()
    }

    /// Adds what `line` has at each place to `found`, up to where it does not go with the pattern.
    pub fn values(&self, line: &str, found: &mut Map<String, Value>) {
        let mut rest = line;
        let mut count = 0;
        for (at, part) in self.0.iter().enumerate() {
            if let Some(text) = part {
                let Some(next) = rest.strip_prefix(text) else {
                    return;
                };
                rest = next;
                continue;
            }
            count += 1;
            let end = match self.0.get(at + 1) {
                None => rest.len(),
                Some(Some(next)) => match rest.find(next) {
                    Some(end) => end,
                    None => return,
                },
                // Nothing tells where the first of two places in a row ends.
                Some(None) => return,
            };
            let values = found
                .entry(format!("<token{count}>"))
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(values) = values {
                values.push(rest[..end].into());
            }
            rest = &rest[end..];
        }
    }
}

#[cfg(test)]
mod tests;
