//! Small language models that turn texts into vectors, say how well a text answers a question ([`ranker`]), or find the
//! words that stand for a text ([`sparse`]), on the processor of the node (ADR 0342): BERT and its relatives, from the files
//! that OpenSearch uses. [`lookup`] finds words without a network. A model comes as an archive ([`package`]) with its [`tokenizer`] and its
//! [`weights`]. The [`network`] gives a vector for each piece of a text, and [`pooling`] makes one of them.

pub mod config;
pub mod lookup;
mod network;
pub mod package;
mod pooling;
pub mod ranker;
pub mod sparse;
pub mod tokenizer;
mod weights;

use std::{fmt, io, path::Path};

use ndarray::{Array1, Axis};

use self::{
    config::{Config, Pooling},
    network::{Linear, Network},
    tokenizer::Tokenizer,
    weights::{Budget, Weights},
};

/// Why a model cannot be used.
#[derive(Debug)]
pub enum Error {
    /// The file cannot be read.
    Io(io::Error),
    Model(String),
    Tokenizer(String),
    /// It needs more memory than the `most` bytes that it may have.
    Memory {
        most: usize,
    },
}

impl Error {
    fn model(reason: impl Into<String>) -> Self {
        Self::Model(reason.into())
    }

    fn tokenizer(reason: impl Into<String>) -> Self {
        Self::Tokenizer(reason.into())
    }

    fn unknown_pieces() -> Self {
        Self::tokenizer("it has pieces that the model does not know")
    }

    fn no_words() -> Self {
        Self::tokenizer("its pieces are no words: Edgewit finds words with a [WordPiece] tokenizer")
    }

    fn misfit() -> Self {
        Self::model("the sizes of its parts do not fit together")
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(to, "The model cannot be read: {err}"),
            Self::Model(reason) => write!(to, "The model cannot be used: {reason}"),
            Self::Tokenizer(reason) => write!(to, "The tokenizer cannot be used: {reason}"),
            Self::Memory { most } => write!(
                to,
                "The model needs more than the {most} bytes of memory that are left for models"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// What every model has.
struct Parts {
    tokenizer: Tokenizer,
    network: Network,
    /// What the names of the network's parts have before them.
    prefix: String,
    /// What is left, for the head.
    weights: Weights,
    bytes: usize,
}

impl Parts {
    /// What the names of parts beside the network have before them: `bert.embeddings` is beside `classifier`. And what the
    /// network itself is called.
    fn beside(&self) -> (&str, &str) {
        let outside = self.prefix.strip_suffix('.').unwrap_or(&self.prefix);
        outside
            .rsplit_once('.')
            .map_or(("", outside), |(outside, own)| {
                (&self.prefix[..=outside.len()], own)
            })
    }

    fn read(dir: &Path, config: &Config, most: usize) -> Result<Self, Error> {
        let tokenizer = Tokenizer::read(&std::fs::read(dir.join(package::TOKENIZER))?)?;
        let mut budget = Budget::new(most);
        let mut weights = Weights::read(&package::model_in(dir), &mut budget)?;
        let prefix = weights
            .prefix()
            .ok_or_else(|| Error::model("it has no [embeddings.word_embeddings.weight]"))?;
        Ok(Self {
            network: Network::read(&mut weights, &prefix, config)?,
            tokenizer,
            prefix,
            weights,
            bytes: budget.used(),
        })
    }
}

/// A model in memory.
#[derive(Debug)]
pub struct Encoder {
    tokenizer: Tokenizer,
    network: Network,
    pooling: Pooling,
    dense: Option<(Linear, bool)>,
    is_normalized: bool,
    /// The bytes of its numbers.
    pub bytes: usize,
}

impl Encoder {
    /// Loads the model that [`package::unpack`] wrote into `dir`, into at most `most` bytes.
    ///
    /// # Errors
    ///
    /// It cannot be read, is of a kind that Edgewit does not know, or is too large.
    pub fn load(dir: &Path, config: &Config, most: usize) -> Result<Self, Error> {
        let Parts {
            tokenizer,
            network,
            mut weights,
            bytes,
            ..
        } = Parts::read(dir, config, most)?;
        let head = std::mem::take(&mut weights.head);
        let dense = match head.dense {
            Some(dense) => Some((Linear::read(&mut weights, &dense.name)?, dense.is_tanh)),
            None => None,
        };
        if dense
            .as_ref()
            .is_some_and(|(dense, _)| dense.inputs() != network.width())
        {
            return Err(Error::misfit());
        }
        // A script that makes one vector itself is not told how.
        let (pooling, is_normalized) = match &head.pooling {
            Some(code) => (Pooling::of_code(code), head.is_normalized),
            None => (config.pooling, config.is_normalized),
        };
        Ok(Self {
            tokenizer,
            network,
            pooling,
            dense,
            is_normalized,
            bytes,
        })
    }

    /// The vector of `text`. What is too long is cut off.
    ///
    /// # Errors
    ///
    /// The tokenizer is that of another model.
    pub fn encode(&self, text: &str) -> Result<Vec<f32>, Error> {
        let mut pieces = self.tokenizer.encode(text);
        pieces.truncate(self.network.most());
        if !self.network.takes(&pieces) {
            return Err(Error::unknown_pieces());
        }
        let vector = self.pooling.apply(&self.network.run(&pieces, &[]));
        Ok(self.finish(vector).to_vec())
    }

    fn finish(&self, mut vector: Array1<f32>) -> Array1<f32> {
        if let Some((dense, is_tanh)) = &self.dense {
            let row = vector.view().insert_axis(Axis(0));
            vector = dense.apply(&row).remove_axis(Axis(0));
            if *is_tanh {
                vector.mapv_inplace(f32::tanh);
            }
        }
        if self.is_normalized {
            vector = pooling::unit(vector);
        }
        vector
    }
}

#[cfg(test)]
mod tests;
