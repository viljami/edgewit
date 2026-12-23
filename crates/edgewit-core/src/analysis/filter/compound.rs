//! `dictionary_decompounder`, after Lucene 10.6's `DictionaryCompoundWordTokenFilter`: a word such as `Donaudampfschiff`, and at
//! its place each word of a list that is in it. Under the Apache licence 2.0, copyright The Apache Software Foundation.

use std::collections::BTreeSet;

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
}

impl Compound {
    /// # Errors
    ///
    /// OpenSearch's for a missing `word_list` or a size below 0, and Edgewit's for a list in a file.
    pub fn define(name: &str, params: &Params) -> Result<Self, Refusal> {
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
        params.refuse(&["word_list_path"])?;
        let lines = params.lines("word_list").ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "word_list must be provided for [{name}], either as a path to a file, or directly"
            ))
        })?;
        let list: Vec<String> = words::of_lines(lines).collect();
        let ignore_case = params.flag("word_list_case", false)?;
        let mut checked = Vec::new();
        for (size, (_, _, lucene)) in given.into_iter().zip(sizes) {
            let size = usize::try_from(size);
            checked
                .push(size.map_err(|_| Refusal::on_use(format!("{lucene} cannot be negative")))?);
        }
        let lengths = list.iter().map(|word| units(word));
        let lengths = lengths.filter(|length| (checked[1]..=checked[2]).contains(length));
        Ok(Self {
            lengths: lengths.collect(),
            list: Words::new(list, ignore_case),
            min_word: checked[0],
            longest,
        })
    }

    /// The most that it makes of `tokens`: at each letter, a part of each length.
    pub fn most(&self, tokens: Size) -> Size {
        let each = |most: usize| tokens.bytes.saturating_mul(most);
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
            let is_long = units(&token.text) >= self.min_word;
            let first = found.len();
            found.push((step, token));
            let mut next = 0;
            while is_long
                && !tokens.budget.is_spent()
                && let word = &found[first].1
                && let Some(letter) = word.text[next..].chars().next()
            {
                let rest = &word.text[next..];
                let mut skipped = letter.len_utf8();
                let mut parts = self.starts(rest);
                if self.longest {
                    parts.drain(..parts.len().saturating_sub(1));
                    skipped = parts
                        .first()
                        .map_or(skipped, |part| skipped.max(part.len()));
                }
                next += skipped;
                let parts: Vec<_> = parts
                    .into_iter()
                    .take_while(|part| tokens.budget.spend(part.len()))
                    .map(|part| {
                        let part = Token {
                            text: part.to_owned(),
                            kind: PART,
                            ..*word
                        };
                        (0, part)
                    })
                    .collect();
                found.extend(parts);
            }
        }
        tokens.put(found, after);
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
