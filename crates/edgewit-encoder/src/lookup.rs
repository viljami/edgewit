//! What takes the place of a sparse model for questions: the pieces of a text, with weights from a table. It has no
//! network, so it is fast.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use crate::{Error, package, sparse::written, tokenizer::Tokenizer};

/// A tokenizer and the weights of its pieces in memory.
#[derive(Debug)]
pub struct Lookup {
    tokenizer: Tokenizer,
    names: HashMap<u32, String>,
    weights: HashMap<String, f32>,
    /// The bytes of its files.
    pub bytes: usize,
}

impl Lookup {
    /// Loads what [`package::unpack`] wrote into `dir`, of at most `most` bytes. Without a table every piece weighs 1.
    ///
    /// # Errors
    ///
    /// It cannot be read, its pieces are no words, or it is too large.
    pub fn load(dir: &Path, most: usize) -> Result<Self, Error> {
        let tokenizer = std::fs::read(dir.join(package::TOKENIZER))?;
        let weights = dir.join(package::WEIGHTS);
        let weights = if weights.exists() {
            std::fs::read(weights)?
        } else {
            b"{}".to_vec()
        };
        let bytes = tokenizer.len() + weights.len();
        if bytes > most {
            return Err(Error::Memory { most });
        }
        let weights = serde_json::from_slice(&weights)
            .map_err(|err| Error::model(format!("[{}] cannot be read: {err}", package::WEIGHTS)))?;
        let tokenizer = Tokenizer::read(&tokenizer)?;
        Ok(Self {
            names: tokenizer.names().ok_or_else(Error::no_words)?,
            tokenizer,
            weights,
            bytes,
        })
    }

    /// The pieces of `text`, or with `is_by_id` their numbers, each once and with its weight. What is too long is cut off.
    #[must_use]
    pub fn words(&self, text: &str, is_by_id: bool) -> Vec<(String, f32)> {
        let mut seen = HashSet::new();
        let pieces = self.tokenizer.encode(text).into_iter();
        pieces
            .filter(|id| seen.insert(*id))
            .filter_map(|id| {
                let name = self.names.get(&id)?;
                let weight = self.weights.get(name).copied().unwrap_or(1.0);
                Some((written(id, name, is_by_id), weight))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
