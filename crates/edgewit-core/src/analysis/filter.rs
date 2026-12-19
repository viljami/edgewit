//! Lucene's token filters as OpenSearch names them: `lowercase`, `uppercase` and `stop`. A removed token leaves a gap
//! in the positions, as Lucene's position increments do.

use super::Token;

/// Lucene's `EnglishAnalyzer.ENGLISH_STOP_WORDS_SET`, the `stop` filter's default (`_english_`).
pub const ENGLISH_STOP_WORDS: [&str; 33] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "if", "in", "into", "is", "it",
    "no", "not", "of", "on", "or", "such", "that", "the", "their", "then", "there", "these",
    "they", "this", "to", "was", "will", "with",
];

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
            Self::Stop { .. } => "stop",
        }
    }

    /// `tokens` after this filter.
    #[must_use]
    pub fn apply(&self, tokens: Vec<Token>) -> Vec<Token> {
        match self {
            Self::Lowercase => tokens
                .into_iter()
                .map(|token| Token {
                    text: lowercase(&token.text),
                    ..token
                })
                .collect(),
            Self::Uppercase => tokens
                .into_iter()
                .map(|token| Token {
                    text: uppercase(&token.text),
                    ..token
                })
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
