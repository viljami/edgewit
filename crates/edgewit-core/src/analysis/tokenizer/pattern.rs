//! Lucene's tokenizers that split with a regular expression: `pattern` with Java's, `simple_pattern` and
//! `simple_pattern_split` with Lucene's own.

use super::{Span, WORD};
use crate::{
    analysis::{budget::Budget, params::Params, refusal::Refusal},
    error::IndexError,
    java_regex::JavaRegex,
    search::lucene_regex::{ALL, Finder, Regex},
};

/// `pattern`: what stands between the matches, or a group of each match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    regex: JavaRegex,
    group: Option<usize>,
}

impl Pattern {
    /// Splits at `regex`.
    #[must_use]
    pub fn split(regex: JavaRegex) -> Self {
        Self { regex, group: None }
    }

    /// # Errors
    ///
    /// `illegal_argument_exception` for an expression that does not compile or has no such group.
    pub fn define(params: &Params) -> Result<Self, Refusal> {
        let regex = JavaRegex::new(
            &params
                .string("pattern")
                .unwrap_or_else(|| r"\W+".to_owned()),
            &params.string("flags").unwrap_or_default(),
        )?;
        let group = usize::try_from(params.int("group")?.unwrap_or(-1)).ok();
        let groups = regex.groups();
        if group.is_some_and(|group| group > groups) {
            return Err(Refusal::on_use(format!(
                "invalid group specified: pattern only has: {groups} capturing groups"
            )));
        }
        Ok(Self { regex, group })
    }

    /// Whether tokens can share text, as those of the group in `(?=(.*)).` do.
    pub(super) fn overlaps(&self) -> bool {
        self.group.is_some() && self.regex.looks_around()
    }

    pub(super) fn spans(&self, text: &str, budget: &mut Budget) -> Vec<Span> {
        let mut spans = Vec::new();
        let mut last = 0;
        let overlaps = self.overlaps();
        for captures in self.regex.captures(text) {
            if let Some(group) = self.group {
                let Some(found) = captures.get(group) else {
                    continue;
                };
                if overlaps && !budget.spend(found.as_str().len()) {
                    break;
                }
                spans.push((found.start(), found.end(), WORD));
            } else if let Some(found) = captures.get(0) {
                spans.push((last, found.start(), WORD));
                last = found.end();
            }
        }
        if self.group.is_none() {
            spans.push((last, text.len(), WORD));
        }
        spans.retain(|(start, end, _)| start < end);
        spans
    }
}

/// `simple_pattern`: the longest matches of an expression; `simple_pattern_split`: what stands between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simple {
    finder: Finder,
    split: bool,
}

impl Simple {
    /// # Errors
    ///
    /// Lucene's message for an expression that does not parse, and Edgewit's for one that it cannot look for.
    pub fn define(split: bool, params: &Params) -> Result<Self, IndexError> {
        let pattern = params.string("pattern").unwrap_or_default();
        let finder = Regex::new(&pattern, ALL, false)
            .and_then(|regex| regex.finder())
            .map_err(IndexError::illegal_argument)?;
        Ok(Self { finder, split })
    }

    pub(super) fn splits(&self) -> bool {
        self.split
    }

    pub(super) fn spans(&self, text: &str) -> Vec<Span> {
        let mut cache = self.finder.cache();
        let mut spans = Vec::new();
        let (mut at, mut last) = (0, 0);
        while let Some(c) = text[at..].chars().next() {
            let found = self.finder.longest(&mut cache, text, at);
            let Some(end) = found.filter(|end| *end > at) else {
                at += c.len_utf8();
                continue;
            };
            if self.split {
                spans.push((last, at, WORD));
                last = end;
            } else {
                spans.push((at, end, WORD));
            }
            at = end;
        }
        if self.split {
            spans.push((last, text.len(), WORD));
        }
        spans.retain(|(start, end, _)| start < end);
        spans
    }
}
