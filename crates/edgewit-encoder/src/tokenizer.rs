//! A text as the numbers of the pieces that a model knows, by the `tokenizer.json` that Hugging Face's `tokenizers` writes
//! for the model.

mod frame;
mod normalizer;
mod precompiled;
mod unigram;
mod wordpiece;
mod words;

use std::collections::HashMap;

use serde::Deserialize;

use self::{
    frame::{Frame, Pair},
    normalizer::Normalizer,
    unigram::Unigram,
    wordpiece::WordPiece,
    words::{Part, Words},
};
use crate::Error;

/// The pieces of a text for a model whose tokenizer names no limit.
const MOST: usize = 512;

#[derive(Deserialize)]
struct Written {
    normalizer: Option<normalizer::Written>,
    pre_tokenizer: Option<Words>,
    model: Model,
    post_processor: Option<frame::Written>,
    truncation: Option<Truncation>,
    #[serde(default)]
    added_tokens: Vec<Added>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Model {
    Tagged(Tagged),
    /// Older files do not say which kind it is.
    WordPiece(WordPiece),
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Tagged {
    WordPiece(WordPiece),
    Unigram(unigram::Written),
}

#[derive(Deserialize)]
struct Truncation {
    max_length: usize,
}

/// A piece that is found in a text as it is, such as `[SEP]`.
#[derive(Debug, Deserialize)]
struct Added {
    id: u32,
    content: String,
    /// Whether it is a mark, and no part of a text.
    #[serde(default)]
    special: bool,
}

#[derive(Debug)]
enum Pieces {
    WordPiece(WordPiece),
    Unigram(Unigram),
}

/// A tokenizer.
#[derive(Debug)]
pub struct Tokenizer {
    added: Vec<Added>,
    steps: Vec<Normalizer>,
    words: Option<Words>,
    pieces: Pieces,
    frame: Frame,
    /// `None` for a model that takes no two texts.
    pair: Option<Pair>,
    /// The most pieces of a text, with its marks.
    pub most: usize,
}

impl Tokenizer {
    /// Reads a `tokenizer.json`.
    ///
    /// # Errors
    ///
    /// It is damaged, or cuts words in a way that Edgewit does not know.
    pub fn read(json: &[u8]) -> Result<Self, Error> {
        let whole: serde_json::Value =
            serde_json::from_slice(json).map_err(|err| Error::tokenizer(err.to_string()))?;
        let kind = whole["model"]["type"].as_str().unwrap_or("WordPiece");
        if !matches!(kind, "WordPiece" | "Unigram") {
            return Err(Error::tokenizer(format!(
                "it cuts words by [{kind}]; Edgewit knows [WordPiece] and [Unigram]"
            )));
        }
        let written: Written =
            serde_json::from_value(whole).map_err(|err| Error::tokenizer(err.to_string()))?;
        let pieces = match written.model {
            Model::Tagged(Tagged::WordPiece(pieces)) | Model::WordPiece(pieces) => {
                Pieces::WordPiece(pieces)
            }
            Model::Tagged(Tagged::Unigram(pieces)) => {
                Pieces::Unigram(pieces.read().ok_or_else(|| {
                    Error::tokenizer("it has no piece for what is unknown, or writes it as bytes")
                })?)
            }
        };
        let mut steps = Vec::new();
        if let Some(normalizer) = written.normalizer {
            normalizer.read(&mut steps)?;
        }
        let mut added = written.added_tokens;
        added.retain(|token| !token.content.is_empty());
        let marks = written.post_processor;
        Ok(Self {
            added,
            steps,
            words: written.pre_tokenizer,
            pieces,
            pair: marks.as_ref().and_then(frame::Written::pair),
            frame: marks.map(frame::Written::read).unwrap_or_default(),
            most: written.truncation.map_or(MOST, |cut| cut.max_length),
        })
    }

    /// The pieces of `text` with the marks around it, at most as many as the model takes.
    #[must_use]
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let marks = self.frame.before.len() + self.frame.after.len();
        let mut ids = self.frame.before.clone();
        ids.extend(self.pieces(text, self.most.saturating_sub(marks)));
        ids.extend(&self.frame.after);
        ids
    }

    /// The piece of each number, but for the marks: `None` when it cuts words in another way than BERT, whose pieces are
    /// words by themselves.
    #[must_use]
    pub fn names(&self) -> Option<HashMap<u32, String>> {
        let Pieces::WordPiece(pieces) = &self.pieces else {
            return None;
        };
        let known = pieces.vocab.iter().map(|(piece, id)| (*id, piece.clone()));
        let mut names: HashMap<u32, String> = known.collect();
        for added in &self.added {
            if added.special {
                names.remove(&added.id);
            } else {
                names.insert(added.id, added.content.clone());
            }
        }
        Some(names)
    }

    /// Whether it knows how to join two texts.
    #[must_use]
    pub const fn takes_pairs(&self) -> bool {
        self.pair.is_some()
    }

    /// The pieces of two texts with the marks around them, at most `most`, and what each is to the model. Of texts that are
    /// too long together, the longer one loses its end first. `None` when the model takes no two texts.
    #[must_use]
    pub fn encode_pair(
        &self,
        one: &str,
        other: &str,
        most: usize,
    ) -> Option<(Vec<u32>, Vec<usize>)> {
        let pair = self.pair.as_ref()?;
        let marks = self.frame.before.len() + pair.between.len() + pair.after.len();
        let most = most.min(self.most).saturating_sub(marks);
        let (mut one, mut other) = (self.pieces(one, most), self.pieces(other, most));
        let shares = shares(one.len(), other.len(), most);
        one.truncate(shares.0);
        other.truncate(shares.1);
        let mut ids = self.frame.before.clone();
        ids.append(&mut one);
        ids.extend(&pair.between);
        let mut kinds = vec![0; ids.len()];
        ids.append(&mut other);
        ids.extend(&pair.after);
        kinds.resize(ids.len(), pair.kind);
        Some((ids, kinds))
    }

    /// The first pieces of `text`, `most` of them.
    fn pieces(&self, text: &str, most: usize) -> Vec<u32> {
        let mut ids = Vec::new();
        let mut rest = text;
        while !rest.is_empty() && (..most).contains(&ids.len()) {
            let (own, found) = match self.next_added(rest) {
                Some((at, added)) => (at, Some(added)),
                None => (rest.len(), None),
            };
            self.cut(&rest[..own], rest.len() == text.len(), &mut ids);
            ids.extend(found.map(|added| added.id));
            rest = &rest[own + found.map_or(0, |added| added.content.len())..];
        }
        ids.truncate(most);
        ids
    }

    /// The first place in `text` with an added piece, the longest there.
    fn next_added(&self, text: &str) -> Option<(usize, &Added)> {
        self.added
            .iter()
            .filter_map(|added| text.find(&added.content).map(|at| (at, added)))
            .min_by_key(|(at, added)| (*at, std::cmp::Reverse(added.content.len())))
    }

    fn cut(&self, text: &str, is_first: bool, ids: &mut Vec<u32>) {
        if text.is_empty() {
            return;
        }
        let mut part = Part {
            text: text.to_owned(),
            is_first,
        };
        for step in &self.steps {
            // A text without its first character does not start where it did.
            let first = part.text.chars().next().map(String::from);
            part.is_first &= first.is_some_and(|first| !step.apply(&first).is_empty());
            part.text = step.apply(&part.text);
        }
        let parts = vec![part];
        let words = match &self.words {
            Some(words) => words.cut(parts),
            None => parts,
        };
        for word in words {
            ids.extend(match &self.pieces {
                Pieces::WordPiece(pieces) => pieces.cut(&word.text),
                Pieces::Unigram(pieces) => pieces.cut(&word.text),
            });
        }
    }
}

/// How many of the `one` and the `other` pieces fit into `most`.
fn shares(one: usize, other: usize, most: usize) -> (usize, usize) {
    if one + other <= most {
        return (one, other);
    }
    let less = one.min(other).min(most / 2);
    if one <= other {
        (less, most - less)
    } else {
        (most - less, less)
    }
}

#[cfg(test)]
mod tests;
