//! Lucene's built-in analyzers as OpenSearch names them (spec §5 M8, ADR 0011): `standard` (the default), `simple`,
//! `whitespace`, `keyword`, `stop`, and one for each [`Language`]. An analyzer turns text into tokens with positions; a
//! removed stop word leaves a gap in the positions, as Lucene's position increments do.

pub mod filter;
pub mod language;
mod porter;
pub mod request;
pub mod run;
mod stemmer;
mod stop_words;
pub mod tokenizer;

use filter::Filter;
use language::Language;
use tokenizer::Tokenizer;

/// OpenSearch's other built-in analyzers, which Edgewit does not have.
/// <https://docs.opensearch.org/3.10/analyzers/supported-analyzers/index/>
const OPENSEARCH_ONLY: [&str; 27] = [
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
    "estonian",
    "french",
    "galician",
    "german",
    "greek",
    "hindi",
    "indonesian",
    "italian",
    "latvian",
    "lithuanian",
    "persian",
    "portuguese",
    "sorani",
    "spanish",
    "swedish",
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
    Language(Language),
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
            _ => {
                let language = Language::ALL.into_iter().find(|l| l.name() == name)?;
                Self::Language(language)
            }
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
            Self::Language(language) => language.name(),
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
            Self::Language(language) => (
                Tokenizer::Standard(tokenizer::MAX_TOKEN_LENGTH),
                language.filters(),
            ),
        }
    }

    /// Whether the analyzer stems words, so that a token may be no word of the text.
    #[must_use]
    pub fn stems(self) -> bool {
        matches!(self, Self::Language(_))
    }

    /// Whether the analyzer has a given stem for `word`, one that no algorithm makes.
    #[must_use]
    pub fn is_given_stem(self, word: &str) -> bool {
        self.parts().1.iter().any(
            |filter| matches!(filter, Filter::Stem(stemmer) if stemmer.is_given(&filter::lowercase(word))),
        )
    }

    /// A pattern that `query_string` looks for among this analyzer's tokens, such as `Wor*`, in their letters. It is
    /// not stemmed.
    #[must_use]
    pub fn normalize(self, pattern: &str) -> String {
        match self {
            Self::Language(language) => language
                .filters()
                .iter()
                .filter(|filter| filter.normalizes())
                .fold(pattern.to_owned(), |text, filter| filter.change(&text)),
            _ => pattern.to_lowercase(),
        }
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
