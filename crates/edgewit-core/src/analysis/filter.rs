//! Lucene's token filters as OpenSearch names them: `lowercase`, `uppercase` and `stop`; and those that only the
//! language analyzers use. A removed token leaves a gap
//! in the positions, as Lucene's position increments do.

use super::{Token, porter};

/// Lucene's `EnglishAnalyzer.ENGLISH_STOP_WORDS_SET`, the `stop` filter's default (`_english_`).
pub const ENGLISH_STOP_WORDS: [&str; 33] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "if", "in", "into", "is", "it",
    "no", "not", "of", "on", "or", "such", "that", "the", "their", "then", "there", "these",
    "they", "this", "to", "was", "will", "with",
];

/// The algorithm that cuts a word to its stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stemmer {
    /// Lucene's `PorterStemFilter`.
    Porter,
    /// Snowball's Finnish stemmer.
    Finnish,
}

impl Stemmer {
    fn stem(self, word: &str) -> String {
        match self {
            Self::Porter => porter::stem(word),
            Self::Finnish => {
                waken_snowball::stem(waken_snowball::Algorithm::Finnish, word).into_owned()
            }
        }
    }
}

/// A token filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    Lowercase,
    Uppercase,
    /// Removes the tokens in `words`; with `ignore_case`, compared in lower case.
    Stop {
        words: Vec<String>,
        ignore_case: bool,
    },
    /// Removes the tokens in a language's sorted list.
    StopWords(&'static [&'static str]),
    /// Lucene's `EnglishPossessiveFilter`: takes the `'s` off the end of a token.
    EnglishPossessive,
    Stem(Stemmer),
}

impl Filter {
    /// The filter OpenSearch names `name`, with its defaults.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "lowercase" => Self::Lowercase,
            "uppercase" => Self::Uppercase,
            "stop" => Self::english_stop(),
            _ => return None,
        })
    }

    /// `stop` with the English stop words.
    #[must_use]
    pub fn english_stop() -> Self {
        Self::Stop {
            words: Self::english_stop_words(),
            ignore_case: false,
        }
    }

    /// [`ENGLISH_STOP_WORDS`], owned.
    #[must_use]
    pub fn english_stop_words() -> Vec<String> {
        ENGLISH_STOP_WORDS
            .iter()
            .map(|&word| word.to_owned())
            .collect()
    }

    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Lowercase => "lowercase",
            Self::Uppercase => "uppercase",
            Self::Stop { .. } | Self::StopWords(_) => "stop",
            Self::EnglishPossessive => "possessive_english",
            Self::Stem(_) => "stemmer",
        }
    }

    /// `tokens` after this filter.
    #[must_use]
    pub fn apply(&self, tokens: Vec<Token>) -> Vec<Token> {
        match self {
            Self::Lowercase => map(tokens, lowercase),
            Self::Uppercase => map(tokens, uppercase),
            Self::EnglishPossessive => map(tokens, without_possessive),
            Self::Stem(stemmer) => map(tokens, |word| stemmer.stem(word)),
            Self::StopWords(words) => tokens
                .into_iter()
                .filter(|token| words.binary_search(&token.text.as_str()).is_err())
                .collect(),
            Self::Stop { words, ignore_case } => tokens
                .into_iter()
                .filter(|token| {
                    if *ignore_case {
                        let text = lowercase(&token.text);
                        !words.iter().any(|word| lowercase(word) == text)
                    } else {
                        !words.contains(&token.text)
                    }
                })
                .collect(),
        }
    }
}

/// `tokens` with each text changed by `change`.
fn map(tokens: Vec<Token>, change: impl Fn(&str) -> String) -> Vec<Token> {
    tokens
        .into_iter()
        .map(|token| Token {
            text: change(&token.text),
            ..token
        })
        .collect()
}

fn without_possessive(word: &str) -> String {
    word.strip_suffix(['s', 'S'])
        .and_then(|word| word.strip_suffix(['\'', '\u{2019}', '\u{FF07}']))
        .unwrap_or(word)
        .to_owned()
}

/// Lucene's `LowerCaseFilter`: each char to its one-char lower case, as Java's `Character.toLowerCase` maps it.
#[must_use]
pub fn lowercase(word: &str) -> String {
    word.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Lucene's `UpperCaseFilter`: each char to its upper case, as Java's `Character.toUpperCase` maps it: a char whose
/// upper case is more than one char, such as `ß`, stays as it is.
fn uppercase(word: &str) -> String {
    word.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
