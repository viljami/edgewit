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
        let find = |piece: &str| self.vocab.get(piece).copied();
        let most = self.max_input_chars_per_word;
        let pieces = edgewit_wordpiece::cut(word, &self.continuing_subword_prefix, most, find);
        pieces.map_or_else(
            || find(&self.unk_token).into_iter().collect(),
            |pieces| pieces.into_iter().map(|(_, id)| id).collect(),
        )
    }
}

#[cfg(test)]
mod tests;
