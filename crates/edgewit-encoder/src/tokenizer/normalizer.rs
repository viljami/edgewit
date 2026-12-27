//! What happens to a text before it is cut into words.

use edgewit_wordpiece::chars::{ACCENTS, CONTROL, MARKS, Set, is_ideograph};
use regex::Regex;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use super::precompiled::Precompiled;
use crate::Error;

/// One step, as `tokenizer.json` writes it.
#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
pub enum Written {
    BertNormalizer {
        clean_text: bool,
        handle_chinese_chars: bool,
        strip_accents: Option<bool>,
        lowercase: bool,
    },
    Lowercase,
    StripAccents,
    #[serde(rename = "NFC")]
    Nfc,
    #[serde(rename = "NFD")]
    Nfd,
    #[serde(rename = "NFKC")]
    Nfkc,
    #[serde(rename = "NFKD")]
    Nfkd,
    Strip {
        strip_left: bool,
        strip_right: bool,
    },
    Replace {
        pattern: Pattern,
        content: String,
    },
    Precompiled {
        precompiled_charsmap: String,
    },
    Sequence {
        normalizers: Vec<Written>,
    },
}

/// What is replaced.
#[derive(Debug, Deserialize)]
pub enum Pattern {
    String(String),
    Regex(String),
}

/// One step, ready to use.
#[derive(Debug)]
pub enum Normalizer {
    CleanText,
    SpaceIdeographs,
    Lowercase,
    /// Leaves out these characters.
    Without(&'static Set),
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
    Strip {
        left: bool,
        right: bool,
    },
    Replace(Regex, String),
    Precompiled(Precompiled),
}

impl Written {
    /// Adds the steps that this stands for to `steps`.
    ///
    /// # Errors
    ///
    /// A pattern or a table cannot be read.
    pub fn read(self, steps: &mut Vec<Normalizer>) -> Result<(), Error> {
        match self {
            Self::BertNormalizer {
                clean_text,
                handle_chinese_chars,
                strip_accents,
                lowercase,
            } => {
                for (is_on, more) in [
                    (clean_text, &mut vec![Normalizer::CleanText]),
                    (handle_chinese_chars, &mut vec![Normalizer::SpaceIdeographs]),
                    (
                        strip_accents.unwrap_or(lowercase),
                        &mut vec![Normalizer::Nfd, Normalizer::Without(&ACCENTS)],
                    ),
                    (lowercase, &mut vec![Normalizer::Lowercase]),
                ] {
                    if is_on {
                        steps.append(more);
                    }
                }
            }
            Self::Lowercase => steps.push(Normalizer::Lowercase),
            Self::StripAccents => steps.push(Normalizer::Without(&MARKS)),
            Self::Nfc => steps.push(Normalizer::Nfc),
            Self::Nfd => steps.push(Normalizer::Nfd),
            Self::Nfkc => steps.push(Normalizer::Nfkc),
            Self::Nfkd => steps.push(Normalizer::Nfkd),
            Self::Strip {
                strip_left: left,
                strip_right: right,
            } => steps.push(Normalizer::Strip { left, right }),
            Self::Replace { pattern, content } => {
                let pattern = match pattern {
                    Pattern::String(text) => regex::escape(&text),
                    Pattern::Regex(pattern) => pattern,
                };
                let pattern = Regex::new(&pattern)
                    .map_err(|err| Error::tokenizer(format!("a pattern cannot be read: {err}")))?;
                steps.push(Normalizer::Replace(pattern, content));
            }
            Self::Precompiled {
                precompiled_charsmap,
            } => {
                let table = Precompiled::read(&precompiled_charsmap)
                    .ok_or_else(|| Error::tokenizer("[precompiled_charsmap] is damaged"))?;
                steps.push(Normalizer::Precompiled(table));
            }
            Self::Sequence { normalizers } => {
                for one in normalizers {
                    one.read(steps)?;
                }
            }
        }
        Ok(())
    }
}

/// `text` without control characters, and with a plain space for each other.
fn clean(text: &str) -> String {
    let is_kept = |char: &char| {
        matches!(char, '\t' | '\n' | '\r') || !(*char == '\u{fffd}' || CONTROL.has(*char))
    };
    text.chars()
        .filter(is_kept)
        .map(|char| if char.is_whitespace() { ' ' } else { char })
        .collect()
}

fn space_ideographs(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len());
    for char in text.chars() {
        if is_ideograph(char) {
            spaced.extend([' ', char, ' ']);
        } else {
            spaced.push(char);
        }
    }
    spaced
}

impl Normalizer {
    /// `text` after this step.
    #[must_use]
    pub fn apply(&self, text: &str) -> String {
        match self {
            Self::CleanText => clean(text),
            Self::SpaceIdeographs => space_ideographs(text),
            Self::Lowercase => text.chars().flat_map(char::to_lowercase).collect(),
            Self::Without(set) => text.chars().filter(|char| !set.has(*char)).collect(),
            Self::Nfc => text.nfc().collect(),
            Self::Nfd => text.nfd().collect(),
            Self::Nfkc => text.nfkc().collect(),
            Self::Nfkd => text.nfkd().collect(),
            Self::Strip { left, right } => {
                let text = if *left { text.trim_start() } else { text };
                (if *right { text.trim_end() } else { text }).to_owned()
            }
            Self::Replace(pattern, content) => pattern
                .replace_all(text, regex::NoExpand(content))
                .into_owned(),
            Self::Precompiled(table) => table.normalize(text),
        }
    }
}

#[cfg(test)]
mod tests;
