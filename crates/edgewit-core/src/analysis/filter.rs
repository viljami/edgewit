//! Lucene's token filters as OpenSearch names them, and those that only the language analyzers use. A removed token leaves
//! a gap in the positions, as Lucene's position increments do.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/index/>

use std::collections::BTreeMap;

use super::{budget::Budget, stemmer::Stemmer, token::Tokens};
use crate::java_regex::{JavaRegex, Replacement};
use normalization::Normalization;
use words::Words;

mod cjk;
pub mod define;
pub mod letters;
pub mod normalization;
mod whole;
pub mod words;

/// Lucene's `EnglishAnalyzer.ENGLISH_STOP_WORDS_SET`, the `stop` filter's default (`_english_`).
pub const ENGLISH_STOP_WORDS: [&str; 33] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "if", "in", "into", "is", "it",
    "no", "not", "of", "on", "or", "such", "that", "the", "their", "then", "there", "these",
    "they", "this", "to", "was", "will", "with",
];

/// What `lowercase` does with the letters of some languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lowercase {
    Any,
    Greek,
    Irish,
    Turkish,
}

/// A token filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    Lowercase(Lowercase),
    Uppercase,
    /// Removes these tokens.
    Stop(Words),
    /// Removes the tokens that are not among these.
    Keep(Words),
    /// Keeps the tokens of these types, or with `exclude` those of other types.
    KeepTypes {
        types: Vec<String>,
        exclude: bool,
    },
    /// Keeps the tokens of `min` to `max` UTF-16 units.
    Length {
        min: usize,
        max: usize,
    },
    Limit {
        max: usize,
        all: bool,
    },
    Unique {
        same_position: bool,
    },
    Fingerprint {
        separator: char,
        max: usize,
    },
    /// Cuts a token after `length` UTF-16 units, and also a pattern when an index defines the filter.
    Truncate {
        length: usize,
        patterns: bool,
    },
    Trim,
    Reverse,
    Replace {
        pattern: JavaRegex,
        with: Replacement,
        all: bool,
    },
    /// Lucene's `ClassicFilter`: takes the `'s` off what the `classic` tokenizer calls an apostrophe word, and the dots
    /// off its acronyms. No tokenizer here has those types.
    Classic,
    AsciiFolding,
    ScandinavianFolding,
    /// Lucene's `EnglishPossessiveFilter`: takes the `'s` off the end of a token.
    EnglishPossessive,
    /// Lucene's `ElisionFilter`: takes one of these articles and the apostrophe after it off the start of a token.
    Elision(Words),
    /// Lucene's `ApostropheFilter`: cuts a token at its first apostrophe.
    Apostrophe,
    /// Lucene's `CJKWidthFilter` and `CJKBigramFilter`: see [`cjk`].
    CjkWidth,
    CjkBigram,
    Normalize(Normalization),
    /// Marks these words, which no stemmer changes then.
    Mark(Words),
    /// Marks the words that match.
    MarkPattern(JavaRegex),
    /// Gives these words a stem, and marks them.
    Overrides(BTreeMap<String, String>),
    Stem(Stemmer),
}

impl Filter {
    /// Changes `tokens` as this filter does.
    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        match self {
            Self::Stop(words) => tokens.retain(|token| !words.contains(&token.text)),
            Self::Keep(words) => tokens.retain(|token| words.contains(&token.text)),
            Self::KeepTypes { types, exclude } => {
                tokens.retain(|token| types.iter().any(|kind| kind == token.kind) != *exclude);
            }
            Self::Length { min, max } => {
                tokens.retain(|token| (*min..=*max).contains(&token.text.encode_utf16().count()));
            }
            Self::Limit { max, all } => whole::limit(tokens, *max, *all),
            Self::Unique { same_position } => whole::unique(tokens, *same_position),
            Self::Fingerprint { separator, max } => whole::fingerprint(tokens, *separator, *max),
            Self::CjkBigram => cjk::pairs(tokens),
            Self::Mark(words) => {
                for token in &mut tokens.list {
                    token.keyword |= words.contains(&token.text);
                }
            }
            Self::MarkPattern(pattern) => {
                for token in &mut tokens.list {
                    token.keyword |= pattern.matches(&token.text);
                }
            }
            Self::Overrides(stems) => {
                for token in tokens.list.iter_mut().filter(|token| !token.keyword) {
                    if let Some(stem) = stems.get(&token.text) {
                        token.text.clone_from(stem);
                        token.keyword = true;
                    }
                }
            }
            Self::Replace { pattern, with, all } => {
                for token in &mut tokens.list {
                    token.text = pattern.replace(&token.text, with, *all, &mut tokens.budget);
                    if tokens.budget.is_spent() {
                        break;
                    }
                }
            }
            Self::Stem(stemmer) => {
                for token in tokens.list.iter_mut().filter(|token| !token.keyword) {
                    token.text = stemmer.stem(&token.text);
                }
            }
            _ => tokens.change(|word| self.change(word)),
        }
    }

    /// The text this filter makes of `word`; the same, for a filter that does more than change letters.
    #[must_use]
    pub fn change(&self, word: &str) -> String {
        match self {
            Self::Lowercase(Lowercase::Any) => letters::lowercase(word),
            Self::Lowercase(Lowercase::Greek) => {
                word.chars().map(letters::greek_lowercase).collect()
            }
            Self::Lowercase(Lowercase::Irish) => letters::irish_lowercase(word),
            Self::Lowercase(Lowercase::Turkish) => letters::turkish_lowercase(word),
            Self::Uppercase => letters::uppercase(word),
            Self::Truncate { length, .. } => letters::truncate(word, *length),
            Self::Trim => word.trim_matches(|c| c <= ' ').to_owned(),
            Self::Reverse => word.chars().rev().collect(),
            Self::Replace { pattern, with, all } => {
                pattern.replace(word, with, *all, &mut Budget::default())
            }
            Self::AsciiFolding => letters::ascii(word),
            Self::ScandinavianFolding => letters::scandinavian_folding(word),
            Self::EnglishPossessive => without_possessive(word),
            Self::Elision(articles) => without_article(word, articles),
            Self::Apostrophe => word
                .split(['\'', '\u{2019}'])
                .next()
                .unwrap_or(word)
                .to_owned(),
            Self::CjkWidth => cjk::usual_width(word),
            Self::Normalize(normalization) => normalization.normalize(word),
            _ => word.to_owned(),
        }
    }

    /// Whether the filter spends a [`Budget`].
    #[must_use]
    pub fn spends(&self) -> bool {
        matches!(self, Self::Replace { .. })
    }

    /// The most bytes that the filter makes of a token of `bytes`, letters that take more in another case or stem aside.
    #[must_use]
    pub fn longest(&self, bytes: usize) -> usize {
        match self {
            Self::Replace { pattern, with, .. } => with.longest(pattern, bytes),
            Self::Fingerprint { max, .. } => bytes.max(max.saturating_mul(4)),
            Self::Overrides(stems) => stems.values().map(String::len).fold(bytes, usize::max),
            _ => bytes,
        }
    }

    /// Whether OpenSearch also applies the filter to a pattern, such as `query_string`'s `Wor*`, and lets a normalizer
    /// have it.
    #[must_use]
    pub fn normalizes(&self) -> bool {
        match self {
            Self::Truncate { patterns, .. } => *patterns,
            Self::Lowercase(_)
            | Self::Uppercase
            | Self::Trim
            | Self::AsciiFolding
            | Self::ScandinavianFolding
            | Self::Elision(_)
            | Self::CjkWidth
            | Self::Normalize(_)
            | Self::Stem(Stemmer::Persian) => true,
            _ => false,
        }
    }

    /// Whether the filter reads or sets Lucene's `KeywordAttribute`, which `_analyze` then shows.
    #[must_use]
    pub fn marks(&self) -> bool {
        matches!(
            self,
            Self::Mark(_)
                | Self::MarkPattern(_)
                | Self::Overrides(_)
                | Self::Stem(_)
                | Self::Truncate { .. }
                | Self::Normalize(Normalization::Bengali | Normalization::Hindi)
        )
    }
}

fn without_possessive(word: &str) -> String {
    word.strip_suffix(['s', 'S'])
        .and_then(|word| word.strip_suffix(['\'', '\u{2019}', '\u{FF07}']))
        .unwrap_or(word)
        .to_owned()
}

fn without_article(word: &str, articles: &Words) -> String {
    word.split_once(['\'', '\u{2019}'])
        .filter(|(article, _)| articles.contains(article))
        .map_or(word, |(_, rest)| rest)
        .to_owned()
}

#[cfg(test)]
mod tests;
