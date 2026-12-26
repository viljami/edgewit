//! Words cut into the longest pieces that a vocabulary has, from the left: what BERT does.

use std::collections::HashMap;

use serde::Deserialize;

/// The vocabulary, as `tokenizer.json` writes it.
#[derive(Debug, Deserialize)]
pub struct WordPiece {
    pub vocab: HashMap<String, u32>,
    pub unk_token: String,
    #[serde(default = "prefix")]
    pub continuing_subword_prefix: String,
    #[serde(default = "most_chars")]
    pub max_input_chars_per_word: usize,
}

fn prefix() -> String {
    "##".to_owned()
}

const fn most_chars() -> usize {
    100
}

impl WordPiece {
    /// The pieces of `word`; the one for unknown words when a part of it is not in the vocabulary.
    #[must_use]
    pub fn cut(&self, word: &str) -> Vec<u32> {
        let pieces = if word.chars().count() > self.max_input_chars_per_word {
            None
        } else {
            self.pieces(word)
        };
        pieces.unwrap_or_else(|| {
            self.vocab
                .get(&self.unk_token)
                .copied()
                .into_iter()
                .collect()
        })
    }

    fn pieces(&self, word: &str) -> Option<Vec<u32>> {
        let mut pieces = Vec::new();
        let mut rest = word;
        while !rest.is_empty() {
            let start = if pieces.is_empty() {
                ""
            } else {
                self.continuing_subword_prefix.as_str()
            };
            let mut ends = rest.char_indices().map(|(at, char)| at + char.len_utf8());
            let (end, id) = ends.by_ref().rev().find_map(|end| {
                let piece = format!("{start}{}", &rest[..end]);
                self.vocab.get(&piece).map(|id| (end, *id))
            })?;
            pieces.push(id);
            rest = &rest[end..];
        }
        Some(pieces)
    }
}

#[cfg(test)]
mod tests;
