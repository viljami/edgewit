//! Lucene's built-in analyzers as OpenSearch names them (spec §5 M8, ADR 0011): `standard` (the default),
//! `simple`, `whitespace`, `keyword` and `stop`. An analyzer turns text into tokens with positions; a removed stop
//! word leaves a gap in the positions, as Lucene's position increments do.

use unicode_segmentation::UnicodeSegmentation;

/// The longest token the standard tokenizer emits, in chars; a longer word is split, as Lucene's
/// `StandardTokenizer` does at its default `max_token_length`.
const MAX_TOKEN_LENGTH: usize = 255;

/// Lucene's `EnglishAnalyzer.ENGLISH_STOP_WORDS_SET`, the `stop` analyzer's default (`_english_`).
const ENGLISH_STOP_WORDS: [&str; 33] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "if", "in", "into", "is", "it",
    "no", "not", "of", "on", "or", "such", "that", "the", "their", "then", "there", "these",
    "they", "this", "to", "was", "will", "with",
];

/// OpenSearch's other built-in analyzers, which Edgewit does not have.
/// <https://docs.opensearch.org/3.10/analyzers/supported-analyzers/index/>
const OPENSEARCH_ONLY: [&str; 37] = [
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
    "english",
    "estonian",
    "finnish",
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
}

/// One token and its position (0-based, counted per analyzed text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub position: u32,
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
        }
    }

    /// The tokens of `text`.
    #[must_use]
    pub fn analyze(self, text: &str) -> Vec<Token> {
        let words: Vec<String> = match self {
            Self::Standard => standard_words(text)
                .iter()
                .map(|word| lowercase(word))
                .collect(),
            Self::Simple | Self::Stop => runs(text, is_letter).map(|run| lowercase(&run)).collect(),
            Self::Whitespace => runs(text, |c| !c.is_whitespace()).collect(),
            Self::Keyword => vec![text.to_owned()],
        };
        let mut tokens = Vec::with_capacity(words.len());
        for (position, word) in (0_u32..).zip(words) {
            if self == Self::Stop && ENGLISH_STOP_WORDS.contains(&word.as_str()) {
                continue;
            }
            tokens.push(Token {
                text: word,
                position,
            });
        }
        tokens
    }
}

/// Unicode word boundaries (UAX #29), as Lucene's `StandardTokenizer` finds them: words with a letter or digit and
/// emoji are kept, each ideograph is its own word, a run of Southeast Asian script is one word, and words over
/// [`MAX_TOKEN_LENGTH`] chars are split.
fn standard_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut southeast_asian = String::new();
    for segment in text.split_word_bounds() {
        if segment.chars().all(is_southeast_asian) {
            southeast_asian.push_str(segment);
            continue;
        }
        if !southeast_asian.is_empty() {
            words.push(std::mem::take(&mut southeast_asian));
        }
        let chars: Vec<char> = segment.chars().collect();
        if chars.iter().any(|&c| is_ideograph(c)) {
            words.extend(split_ideographs(&chars));
        } else if chars.iter().any(|c| c.is_alphanumeric())
            && !chars.iter().all(|&c| is_other_number(c))
        {
            words.extend(split_long(&chars));
        } else if chars.first().is_some_and(|&c| is_emoji(c)) {
            words.push(segment.to_owned());
        }
    }
    if !southeast_asian.is_empty() {
        words.push(southeast_asian);
    }
    words
}

/// `chars` in words of at most [`MAX_TOKEN_LENGTH`] chars.
fn split_long(chars: &[char]) -> impl Iterator<Item = String> + '_ {
    chars
        .chunks(MAX_TOKEN_LENGTH)
        .map(|chunk| chunk.iter().collect())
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

/// A word with ideographs: each ideograph alone, the runs between them as words.
fn split_ideographs(chars: &[char]) -> Vec<String> {
    let mut words = Vec::new();
    let mut run = String::new();
    for &c in chars {
        if is_ideograph(c) {
            if !run.is_empty() {
                words.push(std::mem::take(&mut run));
            }
            words.push(c.to_string());
        } else {
            run.push(c);
        }
    }
    if !run.is_empty() {
        words.push(run);
    }
    words
}

/// Han ideographs and Hiragana, which Lucene emits one character at a time.
fn is_ideograph(c: char) -> bool {
    matches!(u32::from(c),
        0x3040..=0x309F // Hiragana
        | 0x3400..=0x4DBF // CJK extension A
        | 0x4E00..=0x9FFF // CJK unified ideographs
        | 0xF900..=0xFAFF // CJK compatibility ideographs
        | 0x20000..=0x3FFFF) // CJK extensions B and later
}

/// Lucene's `CharTokenizer`: maximal runs of chars that pass `keep`, split at [`MAX_TOKEN_LENGTH`] chars.
fn runs(text: &str, keep: fn(char) -> bool) -> impl Iterator<Item = String> + '_ {
    text.split(move |c: char| !keep(c))
        .filter(|run| !run.is_empty())
        .flat_map(|run| {
            let chars: Vec<char> = run.chars().collect();
            split_long(&chars).collect::<Vec<_>>()
        })
}

/// Java's `Character.isLetter`: alphabetic, but not a letter-like number such as `Ⅷ`.
fn is_letter(c: char) -> bool {
    c.is_alphabetic() && !c.is_numeric()
}

/// Lucene's `LowerCaseFilter`: each char to its one-char lower case, as Java's `Character.toLowerCase` maps it.
fn lowercase(word: &str) -> String {
    word.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

#[cfg(test)]
mod tests;
