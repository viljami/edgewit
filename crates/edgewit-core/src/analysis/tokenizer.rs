//! Lucene's tokenizers as OpenSearch names them. Each token keeps its byte offsets in the text and Lucene's type: `word`,
//! or for `standard` `<ALPHANUM>`, `<NUM>` and the script types.
//! <https://docs.opensearch.org/3.10/analyzers/tokenizers/index/>

use unicode_segmentation::UnicodeSegmentation;

use super::{
    budget::{Budget, cost},
    filter::{growth::Size, letters::lowercase},
    params::Params,
    refusal::Refusal,
    token::{Reads, Token},
};
use crate::error::IndexError;
use classes::CharGroup;
use grams::{Grams, Paths};
use pattern::{Pattern, Simple};

mod classes;
pub mod grams;
pub mod pattern;
mod thai;

/// The longest token a tokenizer emits by default, in chars; a longer one is split, as Lucene does at its default
/// `max_token_length`.
pub const MAX_TOKEN_LENGTH: usize = 255;

const NON_JOINER: char = '\u{200C}';
/// As many bytes as [`NON_JOINER`], so that the offsets stay.
const SPACES: &str = "   ";

/// The Armenian hyphen, apostrophe and abbreviation mark, which end a word in Lucene.
const ARMENIAN_BREAKS: [char; 3] = ['\u{58A}', '\u{55A}', '\u{55F}'];

const WORD: &str = "word";
const ALPHANUM: &str = "<ALPHANUM>";
const NUM: &str = "<NUM>";
const SOUTHEAST_ASIAN: &str = "<SOUTHEAST_ASIAN>";
pub const IDEOGRAPHIC: &str = "<IDEOGRAPHIC>";
pub const HIRAGANA: &str = "<HIRAGANA>";
pub const KATAKANA: &str = "<KATAKANA>";
pub const HANGUL: &str = "<HANGUL>";
const EMOJI: &str = "<EMOJI>";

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
}

impl Tokenizer {
    /// The tokenizer OpenSearch names `name`, with its defaults; `None` when it has none.
    ///
    /// # Errors
    ///
    /// Edgewit's `illegal_argument_exception` for one that only OpenSearch has.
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
            "classic" | "uax_url_email" => {
                return Err(super::params::not_supported(
                    &format!("tokenizer [{kind}]"),
                    "see the compatibility page",
                )
                .into());
            }
            "nGram" => return Err(renamed(kind, "ngram")),
            "edgeNGram" => return Err(renamed(kind, "edge_ngram")),
            _ => return Ok(None),
        }))
    }

    /// How far the tokenizer has read when it emits a token.
    #[must_use]
    pub fn reads(&self) -> Reads {
        match self {
            Self::Keyword | Self::Pattern(_) | Self::Grams(_) | Self::Thai => Reads::All,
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
            Self::Standard(max) | Self::Whitespace(max) => *max,
            Self::Persian | Self::Letter | Self::Lowercase => MAX_TOKEN_LENGTH,
            Self::CharGroup(group) => group.max(),
            Self::Grams(grams) => grams.max(),
            Self::Keyword
            | Self::Pattern(_)
            | Self::SimplePattern(_)
            | Self::Paths(_)
            | Self::Thai => bytes,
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

    /// The tokens of `text`, at positions 0, 1, 2, ..., until `budget` is spent.
    pub fn tokenize(&self, text: &str, budget: &mut Budget) -> Vec<Token> {
        let spans = match self {
            Self::Standard(max) => standard(text, *max),
            Self::Persian => standard(&text.replace(NON_JOINER, SPACES), MAX_TOKEN_LENGTH),
            Self::Whitespace(max) => runs(text, |c| !is_whitespace(c), *max),
            Self::Letter | Self::Lowercase => classes::letters(text, MAX_TOKEN_LENGTH),
            Self::Keyword => vec![(0, text.len(), WORD)],
            Self::Pattern(pattern) => pattern.spans(text, budget),
            Self::SimplePattern(pattern) => pattern.spans(text),
            Self::CharGroup(group) => group.spans(text),
            Self::Grams(grams) => grams.spans(text, budget),
            Self::Thai => thai::spans(text),
            Self::Paths(paths) => return paths.tokens(text, budget),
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
                    length: 1,
                    keyword: false,
                }
            })
            .collect()
    }
}

/// OpenSearch's error for a name that it no longer takes.
fn renamed(old: &str, new: &str) -> Refusal {
    IndexError::illegal_argument(format!(
        "The [{old}] tokenizer name was deprecated pre 1.0. Please change the tokenizer name to [{new}] for indices \
         created in versions 3.0 or higher instead."
    ))
    .into()
}

/// `max_token_length` of the `standard` tokenizer and analyzer.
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

/// Unicode word boundaries (UAX #29), as Lucene's `StandardTokenizer` finds them: words with a letter or digit and
/// emoji are kept, each ideograph is its own word, a run of Southeast Asian script is one word, and words over `max`
/// chars are split.
fn standard(text: &str, max: usize) -> Vec<Span> {
    // Newer versions of Unicode than Lucene's keep words together at these; two spaces take as many bytes.
    let spaced = text
        .contains(ARMENIAN_BREAKS)
        .then(|| text.replace(ARMENIAN_BREAKS, "  "));
    let text = spaced.as_deref().unwrap_or(text);
    let mut spans = Vec::new();
    let mut southeast_asian: Option<(usize, usize)> = None;
    for (start, segment) in text.split_word_bound_indices() {
        let end = start + segment.len();
        if segment.chars().all(is_southeast_asian) {
            southeast_asian = Some((southeast_asian.map_or(start, |(from, _)| from), end));
            continue;
        }
        if let Some((from, to)) = southeast_asian.take() {
            spans.push((from, to, SOUTHEAST_ASIAN));
        }
        if segment.chars().any(is_ideograph) {
            split_ideographs(start, segment, max, &mut spans);
        } else if segment.chars().any(is_word_char) && !segment.chars().all(is_other_number) {
            split_word(start, segment, max, &mut spans);
        } else if segment.chars().next().is_some_and(is_emoji) {
            spans.push((start, end, EMOJI));
        }
    }
    if let Some((from, to)) = southeast_asian {
        spans.push((from, to, SOUTHEAST_ASIAN));
    }
    spans
}

/// The standard tokenizer's type for a word without ideographs.
fn kind(word: &str) -> &'static str {
    let only = |is_script: fn(char) -> bool| {
        word.chars().any(is_script)
            && !word
                .chars()
                .any(|c| (is_word_char(c) || is_connector(c)) && !is_script(c))
    };
    if only(is_katakana) {
        KATAKANA
    } else if only(is_hangul) {
        HANGUL
    } else if word.chars().any(is_letter) {
        ALPHANUM
    } else {
        NUM
    }
}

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

/// A word with ideographs: each ideograph alone, the runs between them as words.
fn split_ideographs(start: usize, word: &str, max: usize, spans: &mut Vec<Span>) {
    let mut run: Option<usize> = None;
    for (at, c) in word.char_indices() {
        if !is_ideograph(c) {
            run.get_or_insert(at);
            continue;
        }
        if let Some(from) = run.take() {
            let piece = &word[from..at];
            split_word(start + from, piece, max, spans);
        }
        let kind = if is_hiragana(c) {
            HIRAGANA
        } else {
            IDEOGRAPHIC
        };
        spans.push((start + at, start + at + c.len_utf8(), kind));
    }
    if let Some(from) = run {
        let piece = &word[from..];
        split_word(start + from, piece, max, spans);
    }
}

/// How many bytes of `text` are its first `max` UTF-16 units, or its first character.
fn window(text: &str, max: usize) -> usize {
    let mut units = 0;
    text.char_indices()
        .map(|(at, c)| (at + c.len_utf8(), c.len_utf16()))
        .take_while(|(_, length)| {
            units += length;
            units <= max
        })
        .last()
        .map_or_else(
            || text.chars().next().map_or(0, char::len_utf8),
            |(end, _)| end,
        )
}

/// A word without ideographs. Lucene reads `max` units at a time, so a longer word is the first word in its first `max`
/// units, and what follows that is read again.
fn split_word(start: usize, word: &str, max: usize, spans: &mut Vec<Span>) {
    let mut from = 0;
    while from < word.len() {
        let rest = &word[from..];
        let window = &rest[..window(rest, max)];
        let piece = if window.len() == rest.len() && from == 0 {
            window
        } else {
            window.split_word_bounds().next().unwrap_or(window)
        };
        if piece.chars().any(is_word_char) {
            spans.push((start + from, start + from + piece.len(), kind(piece)));
        }
        from += piece.len();
    }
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

/// Letters, and the Armenian marks for emphasis, exclamation and question, which are written inside a word.
fn is_letter(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '\u{55B}' | '\u{55C}' | '\u{55E}')
}

fn is_word_char(c: char) -> bool {
    is_letter(c) || c.is_numeric()
}

/// Thai, Lao, Myanmar and Khmer, which Lucene's standard tokenizer keeps in runs (`<SOUTHEAST_ASIAN>`).
fn is_southeast_asian(c: char) -> bool {
    matches!(u32::from(c), 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF)
}

/// Numbers that are neither digits nor letters (Unicode `No`: circled, superscript, fractions), which are not words.
fn is_other_number(c: char) -> bool {
    matches!(u32::from(c),
        0x00B2..=0x00B3 | 0x00B9 | 0x00BC..=0x00BE | 0x2070..=0x2089 | 0x2150..=0x215F | 0x2460..=0x24FF
        | 0x2776..=0x2793 | 0x3192..=0x3195 | 0x3220..=0x3229 | 0x3248..=0x324F | 0x3251..=0x325F
        | 0x3280..=0x3289 | 0x32B1..=0x32BF)
}

/// Pictographic emoji, which the standard tokenizer emits as words (`<EMOJI>`).
fn is_emoji(c: char) -> bool {
    matches!(u32::from(c), 0x1F000..=0x1FAFF | 0x2600..=0x27BF)
}

/// Han ideographs and Hiragana, which Lucene emits one character at a time.
fn is_ideograph(c: char) -> bool {
    is_hiragana(c)
        || matches!(u32::from(c),
            0x3400..=0x4DBF // CJK extension A
            | 0x4E00..=0x9FFF // CJK unified ideographs
            | 0xF900..=0xFAFF // CJK compatibility ideographs
            | 0x20000..=0x3FFFF) // CJK extensions B and later
}

fn is_hiragana(c: char) -> bool {
    matches!(u32::from(c), 0x3040..=0x309F)
}

fn is_katakana(c: char) -> bool {
    matches!(u32::from(c), 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F)
}

/// What may stand inside a word, such as `_` and `.` (UAX #29 `ExtendNumLet`, `MidLetter` and `MidNumLet`).
fn is_connector(c: char) -> bool {
    "_\u{202F}‿⁀⁔︳︴﹍﹎﹏＿'.:·‘’․‧︓﹒﹕＇．：".contains(c)
}

fn is_hangul(c: char) -> bool {
    matches!(u32::from(c), 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF)
}

/// Java's `Character.isWhitespace`: no space that keeps words together, and the separators of ASCII.
fn is_whitespace(c: char) -> bool {
    match c {
        '\u{A0}' | '\u{2007}' | '\u{202F}' | '\u{85}' => false,
        '\u{1C}'..='\u{1F}' => true,
        _ => c.is_whitespace(),
    }
}

#[cfg(test)]
mod tests;
