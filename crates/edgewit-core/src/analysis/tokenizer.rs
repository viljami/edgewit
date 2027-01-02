//! Lucene's tokenizers as OpenSearch names them. Each token keeps its byte offsets in the text and Lucene's type: `word`,
//! or for `standard` `<ALPHANUM>`, `<NUM>` and the script types.
//! <https://docs.opensearch.org/3.10/analyzers/tokenizers/index/>

use super::{
    budget::{Budget, cost},
    filter::{growth::Size, letters::lowercase},
    params::Params,
    refusal::Refusal,
    token::{Reads, Token},
};
use crate::error::IndexError;
pub use boundaries::{HANGUL, HIRAGANA, IDEOGRAPHIC, KATAKANA};
use classes::CharGroup;
use edgewit_wordpiece::bert::Vocabulary;
use grams::{Grams, Paths};
use pattern::{Pattern, Simple};
use tables::UAX_URL_EMAIL;

mod boundaries;
mod classes;
mod classic;
pub mod grams;
pub mod pattern;
mod scanner;
mod tables;
mod thai;

/// The longest token a tokenizer emits by default, in chars; a longer one is split, as Lucene does at its default
/// `max_token_length`.
pub const MAX_TOKEN_LENGTH: usize = 255;

const NON_JOINER: char = '\u{200C}';
/// As many bytes as [`NON_JOINER`], so that the offsets stay.
const SPACES: &str = "   ";

/// The name of the tokenizer and of the analyzer that cut texts as BERT does.
pub const BERT: &str = "bert-uncased";
/// That for texts in many languages (ADR 0512).
pub const MULTILINGUAL: &str = "mbert-uncased";

const WORD: &str = "word";
const ALPHANUM: &str = "<ALPHANUM>";
const NUM: &str = "<NUM>";

/// The longest token Lucene's tokenizers can be set to emit.
const MAX_TOKEN_LIMIT: i32 = 1_048_576;

/// A tokenizer and its settings; a number is its `max_token_length`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tokenizer {
    /// Unicode's word boundaries (UAX #29).
    Standard(usize),
    /// `standard` after Lucene's `PersianCharFilter`, for which a zero width non-joiner is a space.
    Persian,
    Whitespace(usize),
    Letter,
    /// `letter`, in lower case.
    Lowercase,
    /// The whole text.
    Keyword,
    Pattern(Pattern),
    SimplePattern(Box<Simple>),
    CharGroup(CharGroup),
    Grams(Grams),
    Paths(Paths),
    /// The words of a dictionary: see [`thai`].
    Thai,
    Classic(usize),
    /// `standard` with whole URLs and mail addresses.
    UrlEmail(usize),
    /// The pieces that a model knows, each with its weight (ADR 0344).
    Bert(Vocabulary),
}

impl Tokenizer {
    /// The tokenizer OpenSearch names `name`, with its defaults; `None` when it has none.
    ///
    /// # Errors
    ///
    /// Those of [`Self::define`].
    pub fn named(name: &str) -> Result<Option<Self>, Refusal> {
        match name {
            "edge_ngram" => Ok(Some(Self::Grams(Grams::new(true)))),
            _ => Self::define(name, &Params::default(), 1),
        }
    }

    /// The tokenizer of the type `kind` with the settings `params`, in an index whose `max_ngram_diff` is
    /// `max_difference`; `None` for a type that does not exist.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for settings it refuses, and Edgewit's for a tokenizer or a setting that only OpenSearch has.
    pub fn define(
        kind: &str,
        params: &Params,
        max_difference: u64,
    ) -> Result<Option<Self>, Refusal> {
        Ok(Some(match kind {
            "standard" => Self::Standard(standard_length(params)?),
            "whitespace" => Self::Whitespace(char_length(params)?),
            "letter" => Self::Letter,
            "lowercase" => Self::Lowercase,
            "keyword" => Self::Keyword,
            "pattern" => Self::Pattern(Pattern::define(params)?),
            "simple_pattern" => Self::SimplePattern(Box::new(Simple::define(false, params)?)),
            "simple_pattern_split" => Self::SimplePattern(Box::new(Simple::define(true, params)?)),
            "char_group" => Self::CharGroup(CharGroup::define(params)?),
            "ngram" => Self::Grams(Grams::define(false, params, max_difference)?),
            "edge_ngram" => Self::Grams(Grams::define(true, params, max_difference)?),
            "path_hierarchy" | "PathHierarchy" => Self::Paths(Paths::define(params)?),
            "thai" => Self::Thai,
            "classic" => Self::Classic(classic::length(params)?),
            "uax_url_email" => Self::UrlEmail(standard_length(params)?),
            BERT => Self::Bert(Vocabulary::English),
            MULTILINGUAL => Self::Bert(Vocabulary::Multilingual),
            "nGram" => return Err(renamed(kind, "ngram")),
            "edgeNGram" => return Err(renamed(kind, "edge_ngram")),
            _ => return Ok(None),
        }))
    }

    /// How far the tokenizer has read when it emits a token.
    #[must_use]
    pub fn reads(&self) -> Reads {
        match self {
            Self::Keyword | Self::Pattern(_) | Self::Grams(_) | Self::Thai | Self::Bert(_) => {
                Reads::All
            }
            Self::Paths(paths) if paths.reverse() => Reads::All,
            Self::Paths(_) => Reads::Delimiter,
            Self::SimplePattern(pattern) if pattern.splits() => Reads::Delimiter,
            _ => Reads::Token,
        }
    }

    /// The most bytes in one token of a text of `bytes`.
    #[must_use]
    pub fn longest(&self, bytes: usize) -> usize {
        let units = match self {
            Self::Standard(max)
            | Self::Whitespace(max)
            | Self::Classic(max)
            | Self::UrlEmail(max) => *max,
            Self::Persian | Self::Letter | Self::Lowercase => MAX_TOKEN_LENGTH,
            Self::CharGroup(group) => group.max(),
            Self::Grams(grams) => grams.max(),
            Self::Keyword
            | Self::Pattern(_)
            | Self::SimplePattern(_)
            | Self::Paths(_)
            | Self::Thai
            | Self::Bert(_) => bytes,
        };
        units.saturating_mul(4).min(bytes)
    }

    /// The most that the tokens of a text of `bytes` can spend of a [`Budget`]. Only tokens that overlap do.
    #[must_use]
    pub fn spends(&self, bytes: usize) -> usize {
        match self {
            Self::Grams(_) | Self::Paths(_) => {}
            Self::Pattern(pattern) if pattern.overlaps() => {}
            _ => return 0,
        }
        let size = self.size(bytes);
        cost(size.count, size.longest)
    }

    /// What the tokens of a text of `bytes` are at most.
    #[must_use]
    pub fn size(&self, bytes: usize) -> Size {
        let longest = self.longest(bytes);
        let overlapping = match self {
            Self::Grams(grams) => Some(grams.most(bytes)),
            Self::Paths(_) => Some(bytes),
            Self::Pattern(pattern) if pattern.overlaps() => Some(bytes + 1),
            _ => None,
        };
        Size {
            count: overlapping.unwrap_or(bytes),
            bytes: overlapping.map_or(bytes, |count| count.saturating_mul(longest)),
            longest,
        }
    }

    /// Whether the tokens have a `termFrequency` in `_analyze` with `explain`.
    #[must_use]
    pub fn counts(&self) -> bool {
        !matches!(self, Self::CharGroup(_))
    }

    /// Whether it sets payloads, which `_analyze` then shows.
    #[must_use]
    pub fn has_payloads(&self) -> bool {
        self.vocabulary().is_some()
    }

    /// The model whose pieces the tokens are.
    #[must_use]
    pub const fn vocabulary(&self) -> Option<Vocabulary> {
        match self {
            Self::Bert(vocabulary) => Some(*vocabulary),
            _ => None,
        }
    }

    /// The tokens of `text`, at positions 0, 1, 2, ..., until `budget` is spent.
    pub fn tokenize(&self, text: &str, budget: &mut Budget) -> Vec<Token> {
        let spans = match self {
            Self::Standard(max) => boundaries::standard(text, *max),
            Self::Persian => {
                let text = text.replace(NON_JOINER, SPACES);
                boundaries::standard(&text, MAX_TOKEN_LENGTH)
            }
            Self::Whitespace(max) => runs(text, |c| !is_whitespace(c), *max),
            Self::Letter | Self::Lowercase => classes::letters(text, MAX_TOKEN_LENGTH),
            Self::Keyword => vec![(0, text.len(), WORD)],
            Self::Pattern(pattern) => pattern.spans(text, budget),
            Self::SimplePattern(pattern) => pattern.spans(text),
            Self::CharGroup(group) => group.spans(text),
            Self::Grams(grams) => grams.spans(text, budget),
            Self::Thai => thai::spans(text),
            Self::UrlEmail(max) => boundaries::spans(&UAX_URL_EMAIL, text, *max),
            Self::Classic(max) => return classic::tokens(text, *max),
            Self::Paths(paths) => return paths.tokens(text, budget),
            Self::Bert(vocabulary) => return pieces(*vocabulary, text),
        };
        (0_u32..)
            .zip(spans)
            .map(|(position, (start, end, kind))| {
                let word = &text[start..end];
                Token {
                    text: if *self == Self::Lowercase {
                        lowercase(word)
                    } else {
                        word.to_owned()
                    },
                    position,
                    start,
                    end,
                    kind,
                    ..Token::default()
                }
            })
            .collect()
    }
}

/// The pieces of `text` in `vocabulary`. The payload of each is its weight.
fn pieces(vocabulary: Vocabulary, text: &str) -> Vec<Token> {
    let pieces = (0_u32..).zip(vocabulary.pieces(text));
    pieces
        .map(|(position, piece)| Token {
            text: piece.text.to_owned(),
            position,
            start: piece.place.start,
            end: piece.place.end,
            payload: Some(Box::new(piece.weight.to_be_bytes())),
            ..Token::default()
        })
        .collect()
}

/// OpenSearch's error for a name that it no longer takes.
fn renamed(old: &str, new: &str) -> Refusal {
    IndexError::illegal_argument(format!(
        "The [{old}] tokenizer name was deprecated pre 1.0. Please change the tokenizer name to [{new}] for indices \
         created in versions 3.0 or higher instead."
    ))
    .into()
}

/// `max_token_length` of the `standard` tokenizer and analyzer, and of `uax_url_email`.
///
/// # Errors
///
/// OpenSearch's error for a length that is no number or that Lucene refuses.
pub fn standard_length(params: &Params) -> Result<usize, Refusal> {
    match params.int("max_token_length")? {
        None => Ok(MAX_TOKEN_LENGTH),
        Some(max) if max > MAX_TOKEN_LIMIT => Err(Refusal::on_use(format!(
            "maxTokenLength may not exceed {MAX_TOKEN_LIMIT}"
        ))),
        Some(max) => usize::try_from(max)
            .ok()
            .filter(|max| *max > 0)
            .ok_or_else(|| Refusal::on_use("maxTokenLength must be greater than zero")),
    }
}

/// `max_token_length` of Lucene's tokenizers that look at one character at a time.
fn char_length(params: &Params) -> Result<usize, Refusal> {
    let Some(max) = params.int("max_token_length")? else {
        return Ok(MAX_TOKEN_LENGTH);
    };
    usize::try_from(max)
        .ok()
        .filter(|_| (1..=MAX_TOKEN_LIMIT).contains(&max))
        .ok_or_else(|| {
            Refusal::on_use(format!(
                "maxTokenLen must be greater than 0 and less than {MAX_TOKEN_LIMIT} passed: {max}"
            ))
        })
}

/// A token's byte range and type.
type Span = (usize, usize, &'static str);

/// `word`, which starts at byte `start`, in spans that end once they have `max` UTF-16 units.
fn split_long(start: usize, word: &str, max: usize, kind: &'static str, spans: &mut Vec<Span>) {
    let mut from = start;
    let mut units = 0;
    for (at, c) in word.char_indices() {
        if units >= max {
            spans.push((from, start + at, kind));
            from = start + at;
            units = 0;
        }
        units += c.len_utf16();
    }
    spans.push((from, start + word.len(), kind));
}

/// Lucene's `CharTokenizer`: maximal runs of chars that pass `keep`, split at `max` chars.
fn runs(text: &str, keep: fn(char) -> bool, max: usize) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut run: Option<usize> = None;
    for (at, c) in text.char_indices() {
        match (keep(c), run) {
            (true, None) => run = Some(at),
            (false, Some(from)) => {
                split_long(from, &text[from..at], max, WORD, &mut spans);
                run = None;
            }
            _ => {}
        }
    }
    if let Some(from) = run {
        split_long(from, &text[from..], max, WORD, &mut spans);
    }
    spans
}

/// Java's `Character.isWhitespace`: no space that keeps words together, and the separators of ASCII.
pub(super) fn is_whitespace(c: char) -> bool {
    match c {
        '\u{A0}' | '\u{2007}' | '\u{202F}' | '\u{85}' => false,
        '\u{1C}'..='\u{1F}' => true,
        _ => c.is_whitespace(),
    }
}

#[cfg(test)]
mod tests;
