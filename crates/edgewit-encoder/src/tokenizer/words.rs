//! How a text is cut into words, before a word is cut into the pieces that a model knows.

use edgewit_wordpiece::chars::is_punctuation;
use serde::Deserialize;

/// One way of cutting, as `tokenizer.json` writes it.
#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
pub enum Words {
    /// At spaces, and around each punctuation mark.
    BertPreTokenizer,
    WhitespaceSplit,
    /// At spaces, which stay as a mark before each word.
    Metaspace {
        replacement: char,
        #[serde(default)]
        prepend_scheme: Prepend,
        /// How older files say it.
        #[serde(default)]
        add_prefix_space: Option<bool>,
        #[serde(default = "yes")]
        split: bool,
    },
    Sequence {
        pretokenizers: Vec<Words>,
    },
}

/// Whether the first word gets a mark although no space was before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prepend {
    #[default]
    Always,
    First,
    Never,
}

const fn yes() -> bool {
    true
}

/// A part of the text, and whether the text starts with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub is_first: bool,
}

fn at_punctuation(text: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    for char in text.chars() {
        if is_punctuation(char) {
            words.extend([char.to_string(), String::new()]);
        } else if let Some(word) = words.last_mut() {
            word.push(char);
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// `text` cut before each `mark`.
fn before_marks(text: &str, mark: char) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for char in text.chars() {
        match words.last_mut() {
            Some(word) if char != mark => word.push(char),
            _ => words.push(char.to_string()),
        }
    }
    words
}

impl Words {
    /// The words in `parts`.
    #[must_use]
    pub fn cut(&self, parts: Vec<Part>) -> Vec<Part> {
        if let Self::Sequence { pretokenizers } = self {
            return pretokenizers
                .iter()
                .fold(parts, |parts, one| one.cut(parts));
        }
        let mut words = Vec::new();
        for part in parts {
            let starts_at_once = !part.text.starts_with(char::is_whitespace);
            let cut = self.cut_one(&part);
            words.extend(cut.into_iter().enumerate().map(|(at, text)| Part {
                text,
                is_first: part.is_first && starts_at_once && at == 0,
            }));
        }
        words
    }

    fn cut_one(&self, part: &Part) -> Vec<String> {
        let spaced = || part.text.split_whitespace();
        match self {
            Self::BertPreTokenizer => spaced().flat_map(at_punctuation).collect(),
            Self::WhitespaceSplit => spaced().map(str::to_owned).collect(),
            Self::Metaspace {
                replacement,
                prepend_scheme,
                add_prefix_space,
                split,
            } => {
                let mut text = part.text.replace(' ', replacement.encode_utf8(&mut [0; 4]));
                let is_wanted = add_prefix_space.unwrap_or(true)
                    && match prepend_scheme {
                        Prepend::Always => true,
                        Prepend::First => part.is_first,
                        Prepend::Never => false,
                    };
                if is_wanted && !text.is_empty() && !text.starts_with(*replacement) {
                    text.insert(0, *replacement);
                }
                if *split {
                    before_marks(&text, *replacement)
                } else {
                    vec![text]
                }
            }
            Self::Sequence { .. } => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
