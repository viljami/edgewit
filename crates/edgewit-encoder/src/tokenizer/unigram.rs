//! Words cut into the pieces that are likeliest together: what the multilingual models do.

use std::collections::HashMap;

use serde::Deserialize;

/// How much less likely an unknown character is than the least likely piece.
const UNKNOWN: f64 = 10.0;

/// The pieces with the logarithms of how likely they are, as `tokenizer.json` writes them.
#[derive(Debug, Deserialize)]
pub struct Written {
    vocab: Vec<(String, f64)>,
    unk_id: Option<usize>,
    #[serde(default)]
    byte_fallback: bool,
}

/// The pieces, ready to use.
#[derive(Debug)]
pub struct Unigram {
    pieces: HashMap<String, (u32, f64)>,
    unknown: u32,
    /// The score of a character that no piece has.
    unknown_score: f64,
    /// The bytes of the longest piece.
    longest: usize,
}

/// The best way to a place in a word.
#[derive(Clone, Copy)]
struct Way {
    from: usize,
    id: u32,
    score: f64,
}

impl Written {
    /// Makes the pieces ready. Nothing without a piece for what is unknown, or when unknown characters are written as
    /// bytes.
    #[must_use]
    pub fn read(self) -> Option<Unigram> {
        if self.byte_fallback {
            return None;
        }
        let least = self
            .vocab
            .iter()
            .map(|(_, score)| *score)
            .fold(f64::INFINITY, f64::min);
        let longest = self.vocab.iter().map(|(piece, _)| piece.len()).max()?;
        Some(Unigram {
            unknown: u32::try_from(self.unk_id?).ok()?,
            unknown_score: least - UNKNOWN,
            longest,
            pieces: self
                .vocab
                .into_iter()
                .zip(0..)
                .map(|((piece, score), id)| (piece, (id, score)))
                .collect(),
        })
    }
}

impl Unigram {
    /// The pieces of `word`. Unknown characters side by side are one.
    #[must_use]
    pub fn cut(&self, word: &str) -> Vec<u32> {
        let mut ways: Vec<Option<Way>> = vec![None; word.len() + 1];
        for (from, char) in word.char_indices() {
            let so_far = if from == 0 {
                0.0
            } else {
                ways[from].map_or(0.0, |way| way.score)
            };
            let mut offer = |end: usize, id: u32, score: f64| {
                let score = score + so_far;
                if ways[end].is_none_or(|way| score > way.score) {
                    ways[end] = Some(Way { from, id, score });
                }
            };
            let own = from + char.len_utf8();
            let most = word.len().min(from + self.longest);
            let ends = (own..=most).filter(|end| word.is_char_boundary(*end));
            for end in ends {
                if let Some((id, score)) = self.pieces.get(&word[from..end]) {
                    offer(end, *id, *score);
                }
            }
            if !self.pieces.contains_key(&word[from..own]) {
                offer(own, self.unknown, self.unknown_score);
            }
        }
        let mut pieces = Vec::new();
        let mut end = word.len();
        while let Some(way) = ways[end] {
            if way.id != self.unknown || pieces.last() != Some(&self.unknown) {
                pieces.push(way.id);
            }
            end = way.from;
        }
        pieces.reverse();
        pieces
    }
}

#[cfg(test)]
mod tests;
