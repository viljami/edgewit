//! `dictionary_decompounder` and `hyphenation_decompounder`, after Lucene 10.6's `CompoundWordTokenFilterBase`: a word such as
//! `Donaudampfschiff`, and at its place each word of a list that is in it. Under the Apache licence 2.0, copyright The Apache Software Foundation.

mod hyphenated;
mod patterns;

use std::collections::BTreeSet;

use hyphenated::Hyphenated;

use super::{
    growth::Size,
    words::{self, Words},
};
use crate::{
    analysis::{
        params::Params,
        refusal::Refusal,
        token::{Token, Tokens},
    },
    error::IndexError,
};

const PART: &str = "subword";

/// Lengths are in UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compound {
    list: Words,
    min_word: usize,
    /// The lengths of the list's words that a part may have, from the shortest.
    lengths: BTreeSet<usize>,
    /// Only the longest part at each place, and none inside it.
    longest: bool,
    /// Where parts start and end; anywhere without them.
    hyphenated: Option<Hyphenated>,
}

impl Compound {
    /// # Errors
    ///
    /// OpenSearch's for a missing `word_list` or a size below 0, those of [`Params::lines`], and for a filter that is
    /// `hyphenated` those of [`Hyphenated::define`].
    pub fn define(name: &str, params: &Params, hyphenated: bool) -> Result<Self, Refusal> {
        let sizes = [
            ("min_word_size", 5, "minWordSize"),
            ("min_subword_size", 2, "minSubwordSize"),
            ("max_subword_size", 15, "maxSubwordSize"),
        ];
        let mut given = Vec::new();
        for (setting, default, _) in sizes {
            given.push(params.int(setting)?.unwrap_or(default));
        }
        let longest = params.flag("only_longest_match", false)?;
        let lines = params.lines("word_list")?.ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "word_list must be provided for [{name}], either as a path to a file, or directly"
            ))
        })?;
        let list: Vec<String> = words::of_lines(lines).collect();
        let ignore_case = params.flag("word_list_case", false)?;
        let hyphenated = hyphenated.then(|| Hyphenated::define(params, given[1], given[2]));
        let hyphenated = hyphenated.transpose()?;
        let mut checked = Vec::new();
        for (size, (_, _, lucene)) in given.into_iter().zip(sizes) {
            let size = usize::try_from(size);
            checked
                .push(size.map_err(|_| Refusal::on_use(format!("{lucene} cannot be negative")))?);
        }
        let lengths = list.iter().map(|word| units(word));
        // Hyphenated parts may be one letter longer than the word that is found.
        let least = checked[1].saturating_sub(usize::from(hyphenated.is_some()));
        let lengths = lengths.filter(|length| (least..=checked[2]).contains(length));
        Ok(Self {
            lengths: lengths.collect(),
            list: Words::new(list, ignore_case),
            min_word: checked[0],
            longest,
            hyphenated,
        })
    }

    /// The most that it makes of `tokens`: at each letter, a part of each length, or two of hyphenated ones.
    pub fn most(&self, tokens: Size) -> Size {
        let same = 1 + usize::from(self.hyphenated.is_some());
        let each = |most: usize| tokens.bytes.saturating_mul(most).saturating_mul(same);
        // A UTF-16 unit takes three bytes at most.
        let letters: usize = self.lengths.iter().map(|length| length * 3).sum();
        Size {
            count: tokens.count.saturating_add(each(self.lengths.len())),
            bytes: tokens.bytes.saturating_add(each(letters)),
            ..tokens
        }
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        let (steps, after) = tokens.take();
        let mut found = Vec::with_capacity(steps.len());
        for (step, token) in steps {
            let mut parts = Vec::new();
            if units(&token.text) >= self.min_word {
                let add = |part: String| {
                    let fits = tokens.budget.spend(part.len());
                    if fits {
                        parts.push(part);
                    }
                    fits
                };
                _ = match &self.hyphenated {
                    Some(hyphenated) => hyphenated.parts(self, &token.text, add),
                    None => self.parts(&token.text, add),
                };
            }
            let parts = parts.into_iter().map(|text| {
                let part = Token {
                    text,
                    kind: PART,
                    ..token.clone()
                };
                (0, part)
            });
            let parts: Vec<_> = parts.collect();
            found.push((step, token));
            found.extend(parts);
        }
        tokens.put(found, after);
    }

    /// Gives `add` each part of `word`, until it takes no more.
    fn parts(&self, word: &str, mut add: impl FnMut(String) -> bool) -> Option<()> {
        let mut next = 0;
        while let Some(letter) = word[next..].chars().next() {
            let mut skipped = letter.len_utf8();
            let mut parts = self.starts(&word[next..]);
            if self.longest {
                parts.drain(..parts.len().saturating_sub(1));
                skipped = parts
                    .first()
                    .map_or(skipped, |part| skipped.max(part.len()));
            }
            next += skipped;
            for part in parts {
                add(part.to_owned()).then_some(())?;
            }
        }
        Some(())
    }

    /// The words of the list that `rest` starts with, from the shortest.
    fn starts<'a>(&self, rest: &'a str) -> Vec<&'a str> {
        let mut letters = rest.char_indices();
        let (mut length, mut end) = (0, 0);
        let mut found = Vec::new();
        for wanted in &self.lengths {
            while length < *wanted
                && let Some((at, c)) = letters.next()
            {
                length += c.len_utf16();
                end = at + c.len_utf8();
            }
            if length < *wanted {
                break;
            }
            if length == *wanted && self.list.contains(&rest[..end]) {
                found.push(&rest[..end]);
            }
        }
        found
    }
}

fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}
