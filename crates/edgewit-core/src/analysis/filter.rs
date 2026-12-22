//! Lucene's token filters as OpenSearch names them: `lowercase`, `uppercase` and `stop`; and those that only the
//! language analyzers use. A removed token leaves a gap
//! in the positions, as Lucene's position increments do.

use std::{borrow::Cow, sync::LazyLock};

use fancy_regex::{Captures, Regex};

use super::{Token, stemmer::Stemmer};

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
    /// Removes the tokens in a language's sorted list.
    StopWords(&'static [&'static str]),
    /// Lucene's `EnglishPossessiveFilter`: takes the `'s` off the end of a token.
    EnglishPossessive,
    /// Lucene's `ElisionFilter`: takes one of these articles and the apostrophe after it off the start of a token.
    Elision(&'static [&'static str]),
    /// Lucene's `ApostropheFilter`: cuts a token at its first apostrophe.
    Apostrophe,
    /// Lucene's `IrishLowerCaseFilter`.
    IrishLowercase,
    /// Lucene's `TurkishLowerCaseFilter`.
    TurkishLowercase,
    /// Lucene's `RomanianNormalizationFilter`: `ş` and `ţ` with a cedilla become `ș` and `ț` with a comma.
    RomanianNormalization,
    /// Lucene's `GermanNormalizationFilter`: `ä` and `ae` become `a`, and so on; `ß` becomes `ss`.
    GermanNormalization,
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
            Self::Elision(_) => "elision",
            Self::Apostrophe => "apostrophe",
            Self::IrishLowercase => "irish_lowercase",
            Self::TurkishLowercase => "turkish_lowercase",
            Self::RomanianNormalization => "romanian_normalization",
            Self::GermanNormalization => "german_normalization",
            Self::Stem(_) => "stemmer",
        }
    }

    /// `tokens` after this filter.
    #[must_use]
    pub fn apply(&self, tokens: Vec<Token>) -> Vec<Token> {
        match self {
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
            _ => tokens
                .into_iter()
                .map(|token| Token {
                    text: self.change(&token.text),
                    ..token
                })
                .collect(),
        }
    }

    /// The text this filter makes of `word`; the same, for a filter that only removes tokens.
    #[must_use]
    pub fn change(&self, word: &str) -> String {
        match self {
            Self::Lowercase => lowercase(word),
            Self::Uppercase => uppercase(word),
            Self::EnglishPossessive => without_possessive(word),
            Self::Elision(articles) => without_article(word, articles),
            Self::Apostrophe => word
                .split(['\'', '\u{2019}'])
                .next()
                .unwrap_or(word)
                .to_owned(),
            Self::IrishLowercase => irish_lowercase(word),
            Self::TurkishLowercase => turkish_lowercase(word),
            Self::RomanianNormalization => word
                .chars()
                .map(|c| match c {
                    'ş' => 'ș',
                    'ţ' => 'ț',
                    _ => c,
                })
                .collect(),
            Self::GermanNormalization => german_normalization(word),
            Self::Stem(stemmer) => stemmer.stem(word),
            Self::Stop { .. } | Self::StopWords(_) => word.to_owned(),
        }
    }

    /// Whether Lucene also applies the filter to a pattern, such as `query_string`'s `Wor*`.
    #[must_use]
    pub fn normalizes(&self) -> bool {
        !matches!(
            self,
            Self::Stop { .. }
                | Self::StopWords(_)
                | Self::EnglishPossessive
                | Self::Apostrophe
                | Self::Stem(_)
        )
    }
}

fn without_possessive(word: &str) -> String {
    word.strip_suffix(['s', 'S'])
        .and_then(|word| word.strip_suffix(['\'', '\u{2019}', '\u{FF07}']))
        .unwrap_or(word)
        .to_owned()
}

fn without_article(word: &str, articles: &[&str]) -> String {
    word.split_once(['\'', '\u{2019}'])
        .filter(|(article, _)| articles.contains(&lowercase(article).as_str()))
        .map_or(word, |(_, rest)| rest)
        .to_owned()
}

/// `word` with one spelling of the umlauts: `ä`, `ö`, `ü`, `ae`, `oe` and `ue` become `a`, `o` and `u`. An `ue` stays after
/// a vowel or a `q`, as in `Bauer` and `Quelle`.
fn german_normalization(word: &str) -> String {
    #[derive(PartialEq)]
    enum After {
        Vowel,
        /// `a`, `o`, or a `u` that an `e` may follow as part of an umlaut.
        Umlaut,
        Other,
    }
    let mut out = String::with_capacity(word.len());
    let mut after = After::Other;
    for c in word.chars() {
        if c == 'e' && after == After::Umlaut {
            after = After::Vowel;
            continue;
        }
        after = match c {
            'a' | 'o' => After::Umlaut,
            'u' if after == After::Other => After::Umlaut,
            'u' | 'e' | 'i' | 'q' | 'y' | 'ä' | 'ö' | 'ü' => After::Vowel,
            _ => After::Other,
        };
        match c {
            'ä' => out.push('a'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            _ => out.push(c),
        }
    }
    out
}

/// Lower case, with a hyphen after the `n` or `t` that Irish puts before a capital vowel: `nAthair` is `n-athair`.
fn irish_lowercase(word: &str) -> String {
    let mut chars = word.chars();
    match (chars.next(), chars.next()) {
        (
            Some(prefix @ ('n' | 't')),
            Some('A' | 'E' | 'I' | 'O' | 'U' | 'Á' | 'É' | 'Í' | 'Ó' | 'Ú'),
        ) => format!("{prefix}-{}", lowercase(&word[1..])),
        _ => lowercase(word),
    }
}

/// Lower case, where `I` becomes `ı`, and `İ` and an `I` with a combining dot become `i`.
fn turkish_lowercase(word: &str) -> String {
    static WITH_DOT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"I(\p{Mn}*\x{307}\p{Mn}*)").ok());
    let dotted = WITH_DOT.as_ref().map_or(Cow::Borrowed(word), |with_dot| {
        with_dot.replace_all(word, |found: &Captures<'_, str>| {
            format!("i{}", found[1].replace('\u{307}', ""))
        })
    });
    lowercase(&dotted.replace('I', "ı"))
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
