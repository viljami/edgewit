//! Lucene's tokenizers as OpenSearch names them: `standard` (UAX #29 word boundaries), `whitespace`, `letter`,
//! `lowercase` (letters, lowercased) and `keyword` (the whole text). Each token keeps its byte offsets in the text
//! and Lucene's type: `word` for the character tokenizers, `<ALPHANUM>`, `<NUM>` and the script types for
//! `standard`.

use unicode_segmentation::UnicodeSegmentation;

use super::Token;

/// The longest token a tokenizer emits by default, in chars; a longer one is split, as Lucene does at its default
/// `max_token_length`.
pub const MAX_TOKEN_LENGTH: usize = 255;

const NON_JOINER: char = '\u{200C}';
/// As many bytes as [`NON_JOINER`], so that the offsets stay.
const SPACES: &str = "   ";

const WORD: &str = "word";
const ALPHANUM: &str = "<ALPHANUM>";
const NUM: &str = "<NUM>";
const SOUTHEAST_ASIAN: &str = "<SOUTHEAST_ASIAN>";
pub const IDEOGRAPHIC: &str = "<IDEOGRAPHIC>";
pub const HIRAGANA: &str = "<HIRAGANA>";
pub const KATAKANA: &str = "<KATAKANA>";
pub const HANGUL: &str = "<HANGUL>";
const EMOJI: &str = "<EMOJI>";

/// A tokenizer and its `max_token_length`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tokenizer {
    Standard(usize),
    /// `standard` after Lucene's `PersianCharFilter`, for which a zero width non-joiner is a space.
    Persian,
    Whitespace(usize),
    Letter,
    Lowercase,
    Keyword,
}

impl Tokenizer {
    /// The tokenizer OpenSearch names `name`, with its defaults.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "standard" => Self::Standard(MAX_TOKEN_LENGTH),
            "whitespace" => Self::Whitespace(MAX_TOKEN_LENGTH),
            "letter" => Self::Letter,
            "lowercase" => Self::Lowercase,
            "keyword" => Self::Keyword,
            _ => return None,
        })
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard(_) | Self::Persian => "standard",
            Self::Whitespace(_) => "whitespace",
            Self::Letter => "letter",
            Self::Lowercase => "lowercase",
            Self::Keyword => "keyword",
        }
    }

    /// The tokens of `text`, at positions 0, 1, 2, ...
    #[must_use]
    pub fn tokenize(self, text: &str) -> Vec<Token> {
        let spans = match self {
            Self::Standard(max) => standard(text, max),
            Self::Persian => standard(&text.replace(NON_JOINER, SPACES), MAX_TOKEN_LENGTH),
            Self::Whitespace(max) => runs(text, |c| !c.is_whitespace(), max),
            Self::Letter | Self::Lowercase => runs(text, is_letter, MAX_TOKEN_LENGTH),
            Self::Keyword => vec![(0, text.len(), WORD)],
        };
        (0_u32..)
            .zip(spans)
            .map(|(position, (start, end, kind))| {
                let word = &text[start..end];
                Token {
                    text: if self == Self::Lowercase {
                        super::filter::lowercase(word)
                    } else {
                        word.to_owned()
                    },
                    position,
                    start,
                    end,
                    kind,
                }
            })
            .collect()
    }
}

/// A token's byte range and type.
type Span = (usize, usize, &'static str);

/// Unicode word boundaries (UAX #29), as Lucene's `StandardTokenizer` finds them: words with a letter or digit and
/// emoji are kept, each ideograph is its own word, a run of Southeast Asian script is one word, and words over `max`
/// chars are split.
fn standard(text: &str, max: usize) -> Vec<Span> {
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
        } else if segment.chars().any(char::is_alphanumeric)
            && !segment.chars().all(is_other_number)
        {
            split_long(start, segment, max, kind(segment), &mut spans);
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
                .any(|c| (c.is_alphanumeric() || is_connector(c)) && !is_script(c))
    };
    if only(is_katakana) {
        KATAKANA
    } else if only(is_hangul) {
        HANGUL
    } else if word.chars().any(char::is_alphabetic) {
        ALPHANUM
    } else {
        NUM
    }
}

/// `word`, which starts at byte `start`, in spans of at most `max` chars.
fn split_long(start: usize, word: &str, max: usize, kind: &'static str, spans: &mut Vec<Span>) {
    let mut from = start;
    for (count, (at, _)) in word.char_indices().enumerate() {
        if count > 0 && count % max == 0 {
            spans.push((from, start + at, kind));
            from = start + at;
        }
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
            split_long(start + from, piece, max, kind(piece), spans);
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
        split_long(start + from, piece, max, kind(piece), spans);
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

/// Java's `Character.isLetter`: alphabetic, but not a letter-like number such as `Ⅷ`.
fn is_letter(c: char) -> bool {
    c.is_alphabetic() && !c.is_numeric()
}

#[cfg(test)]
mod tests;
