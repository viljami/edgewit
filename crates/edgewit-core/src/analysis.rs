//! Lucene's built-in analyzers as OpenSearch names them (spec §5 M8, ADR 0011): `standard` (the default),
//! `simple`, `whitespace`, `keyword`, `stop`, and the languages `english` and `finnish` (ADR 0113). An analyzer turns text into tokens with positions; a removed stop
//! word leaves a gap in the positions, as Lucene's position increments do.

pub mod filter;
mod porter;
pub mod request;
pub mod run;
mod stop_words;
pub mod tokenizer;

use filter::{Filter, Stemmer};
use tokenizer::Tokenizer;

/// OpenSearch's other built-in analyzers, which Edgewit does not have.
/// <https://docs.opensearch.org/3.10/analyzers/supported-analyzers/index/>
const OPENSEARCH_ONLY: [&str; 35] = [
    "pattern",
    "fingerprint",
    "arabic",
    "armenian",
    "basque",
    "bengali",
    "brazilian",
    "bulgarian",
    "catalan",
    "cjk",
    "czech",
    "danish",
    "dutch",
    "estonian",
    "french",
    "galician",
    "german",
    "greek",
    "hindi",
    "hungarian",
    "indonesian",
    "irish",
    "italian",
    "latvian",
    "lithuanian",
    "norwegian",
    "persian",
    "portuguese",
    "romanian",
    "russian",
    "sorani",
    "spanish",
    "swedish",
    "turkish",
    "thai",
];

/// The analyzers Edgewit has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Analyzer {
    Standard,
    Simple,
    Whitespace,
    Keyword,
    Stop,
    English,
    Finnish,
}

/// One token: its text, its position (0-based, counted per analyzed text), its byte offsets in the text, and its
/// Lucene type, such as `<ALPHANUM>` or `word`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub position: u32,
    pub start: usize,
    pub end: usize,
    pub kind: &'static str,
}

impl Analyzer {
    /// The analyzer OpenSearch names `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "standard" => Self::Standard,
            "simple" => Self::Simple,
            "whitespace" => Self::Whitespace,
            "keyword" => Self::Keyword,
            "stop" => Self::Stop,
            "english" => Self::English,
            "finnish" => Self::Finnish,
            _ => return None,
        })
    }

    /// Whether `name` is one of OpenSearch's built-in analyzers that Edgewit does not have.
    #[must_use]
    pub fn opensearch_only(name: &str) -> bool {
        OPENSEARCH_ONLY.contains(&name)
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Simple => "simple",
            Self::Whitespace => "whitespace",
            Self::Keyword => "keyword",
            Self::Stop => "stop",
            Self::English => "english",
            Self::Finnish => "finnish",
        }
    }

    /// The tokenizer and the filters this analyzer is built from, as Lucene builds it.
    #[must_use]
    pub fn parts(self) -> (Tokenizer, Vec<Filter>) {
        match self {
            Self::Standard => (
                Tokenizer::Standard(tokenizer::MAX_TOKEN_LENGTH),
                vec![Filter::Lowercase],
            ),
            Self::Simple => (Tokenizer::Lowercase, Vec::new()),
            Self::Whitespace => (
                Tokenizer::Whitespace(tokenizer::MAX_TOKEN_LENGTH),
                Vec::new(),
            ),
            Self::Keyword => (Tokenizer::Keyword, Vec::new()),
            Self::Stop => (Tokenizer::Lowercase, vec![Filter::english_stop()]),
            Self::English => (
                Tokenizer::Standard(tokenizer::MAX_TOKEN_LENGTH),
                vec![
                    Filter::EnglishPossessive,
                    Filter::Lowercase,
                    Filter::StopWords(&filter::ENGLISH_STOP_WORDS),
                    Filter::Stem(Stemmer::Porter),
                ],
            ),
            Self::Finnish => (
                Tokenizer::Standard(tokenizer::MAX_TOKEN_LENGTH),
                vec![
                    Filter::Lowercase,
                    Filter::StopWords(&stop_words::FINNISH),
                    Filter::Stem(Stemmer::Finnish),
                ],
            ),
        }
    }

    /// Whether the analyzer stems words, so that a token may be no word of the text.
    #[must_use]
    pub fn stems(self) -> bool {
        matches!(self, Self::English | Self::Finnish)
    }

    /// The tokens of `text`.
    #[must_use]
    pub fn analyze(self, text: &str) -> Vec<Token> {
        let (tokenizer, filters) = self.parts();
        filters
            .iter()
            .fold(tokenizer.tokenize(text), |tokens, filter| {
                filter.apply(tokens)
            })
    }
}

#[cfg(test)]
mod tests;
