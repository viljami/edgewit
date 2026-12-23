//! Tokenizers that split at kinds of characters: `char_group`, and the `token_chars` of `ngram` and `edge_ngram`.

use std::{fmt::Write as _, sync::LazyLock};

use super::{Span, WORD, char_length, split_long};
use crate::{
    analysis::{params::Params, refusal::Refusal},
    error::IndexError,
    java_regex::JavaRegex,
};

/// Java's `Character.isWhitespace`, inside a class.
const WHITESPACE: &str =
    r"\x09-\x0D\x1C-\x20\u{1680}\u{2000}-\u{2006}\u{2008}-\u{200A}\u{2028}\u{2029}\u{205F}\u{3000}";

/// What `token_chars` may name, in the order OpenSearch lists them, and the members of each class.
const KINDS: [(&str, &str); 36] = [
    ("symbol", r"\p{S}"),
    ("private_use", r"\p{Co}"),
    ("paragraph_separator", r"\p{Zp}"),
    ("start_punctuation", r"\p{Ps}"),
    ("unassigned", r"\p{Cn}"),
    ("enclosing_mark", r"\p{Me}"),
    ("connector_punctuation", r"\p{Pc}"),
    ("letter_number", r"\p{Nl}"),
    ("other_number", r"\p{No}"),
    ("math_symbol", r"\p{Sm}"),
    ("lowercase_letter", r"\p{Ll}"),
    ("space_separator", r"\p{Zs}"),
    ("surrogate", ""),
    ("initial_quote_punctuation", r"\p{Pi}"),
    ("decimal_digit_number", r"\p{Nd}"),
    ("digit", r"\p{Nd}"),
    ("other_punctuation", r"\p{Po}"),
    ("dash_punctuation", r"\p{Pd}"),
    ("currency_symbol", r"\p{Sc}"),
    ("non_spacing_mark", r"\p{Mn}"),
    ("custom", ""),
    ("format", r"\p{Cf}"),
    ("modifier_letter", r"\p{Lm}"),
    ("control", r"\p{Cc}"),
    ("uppercase_letter", r"\p{Lu}"),
    ("other_symbol", r"\p{So}"),
    ("end_punctuation", r"\p{Pe}"),
    ("modifier_symbol", r"\p{Sk}"),
    ("other_letter", r"\p{Lo}"),
    ("line_separator", r"\p{Zl}"),
    ("titlecase_letter", r"\p{Lt}"),
    ("letter", r"\p{L}"),
    ("punctuation", r"\p{P}"),
    ("combining_spacing_mark", r"\p{Mc}"),
    ("final_quote_punctuation", r"\p{Pf}"),
    ("whitespace", WHITESPACE),
];

/// An expression for a run of the characters that `names` name; `custom` are those of `custom_token_chars`.
pub fn runs_of(names: &[String], custom: Option<&str>) -> Result<JavaRegex, IndexError> {
    let mut members = String::new();
    for name in names {
        let name = name.trim().to_lowercase();
        if name == "custom" {
            members.push_str(&literals(custom.ok_or_else(|| {
                IndexError::illegal_argument(
                    "Token type: 'custom' requires setting `custom_token_chars`",
                )
            })?));
            continue;
        }
        let Some((_, class)) = KINDS.iter().find(|(kind, _)| *kind == name) else {
            let known: Vec<&str> = KINDS.iter().map(|(kind, _)| *kind).collect();
            return Err(IndexError::illegal_argument(format!(
                "Unknown token type: '{name}', must be one of [{}]",
                known.join(", ")
            )));
        };
        members.push_str(class);
    }
    if members.is_empty() {
        // No character is a surrogate in UTF-8.
        members.push_str(r"&&[^\x00-\u{10FFFF}]");
    }
    JavaRegex::native(&format!("[{members}]+"))
}

/// `chars` as members of a class.
fn literals(chars: &str) -> String {
    chars.chars().fold(String::new(), |mut out, c| {
        let _ = write!(out, "\\u{{{:X}}}", u32::from(c));
        out
    })
}

/// Where `runs` matches in `text`.
pub fn found(runs: &JavaRegex, text: &str) -> Vec<(usize, usize)> {
    runs.captures(text)
        .filter_map(|captures| captures.get(0).map(|run| (run.start(), run.end())))
        .collect()
}

/// The runs of characters that Java's `Character.isLetter` takes.
pub(super) fn letters(text: &str, max: usize) -> Vec<Span> {
    static LETTERS: LazyLock<Option<JavaRegex>> =
        LazyLock::new(|| JavaRegex::native(r"\p{L}+").ok());
    LETTERS
        .as_ref()
        .map_or_else(Vec::new, |letters| split_runs(letters, text, max))
}

/// Where `runs` matches in `text`, in pieces of at most `max` chars.
fn split_runs(runs: &JavaRegex, text: &str, max: usize) -> Vec<Span> {
    let mut spans = Vec::new();
    for (from, to) in found(runs, text) {
        split_long(from, &text[from..to], max, WORD, &mut spans);
    }
    spans
}

/// `char_group`: the runs of characters that are not in a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharGroup {
    runs: JavaRegex,
    max: usize,
}

impl CharGroup {
    /// # Errors
    ///
    /// OpenSearch's error for an entry of `tokenize_on_chars` that is neither one character nor a known class.
    pub fn define(params: &Params) -> Result<Self, Refusal> {
        let mut members = String::new();
        for entry in params.list("tokenize_on_chars").unwrap_or_default() {
            match entry.as_str() {
                "letter" => members.push_str(r"\p{L}"),
                "digit" => members.push_str(r"\p{Nd}"),
                "whitespace" => members.push_str(WHITESPACE),
                "punctuation" => members.push_str(r"\p{P}"),
                "symbol" => members.push_str(r"\p{S}"),
                _ => members.push_str(&literals(&one(&entry)?.to_string())),
            }
        }
        Ok(Self {
            runs: JavaRegex::native(&if members.is_empty() {
                "(?s).+".to_owned()
            } else {
                format!("[^{members}]+")
            })?,
            max: char_length(params)?,
        })
    }

    /// The longest token, in UTF-16 units.
    pub(super) fn max(&self) -> usize {
        self.max
    }

    pub(super) fn spans(&self, text: &str) -> Vec<Span> {
        split_runs(&self.runs, text, self.max)
    }
}

/// A character, or an escape for one: `\n`, `\u0041`.
fn one(entry: &str) -> Result<char, IndexError> {
    let invalid = || IndexError::illegal_argument(format!("Invalid escaped char in [{entry}]"));
    let mut chars = entry.chars();
    match (chars.next(), chars.next(), chars.as_str()) {
        (Some(c), None, _) => Ok(c),
        (Some('\\'), Some('u'), code) => u32::from_str_radix(code, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(invalid),
        (Some('\\'), Some(c), "") => Ok(match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{C}',
            '\\' => '\\',
            _ => return Err(invalid()),
        }),
        _ => Err(invalid()),
    }
}
