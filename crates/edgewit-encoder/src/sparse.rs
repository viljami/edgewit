//! Models that find the words that stand for a text, those in it and others, each with how much it says: sparse encoders.
//! For each piece of the text the model says how well each piece of its vocabulary fits there, and the best of each counts.
//! <https://arxiv.org/abs/2109.10086>

use std::{collections::HashMap, path::Path};

use ndarray::{Array1, Array2, ArrayView2, Axis};

use crate::{
    Error, Parts,
    config::Config,
    network::{self, Linear, Network, Norm, math::bend},
    tokenizer::Tokenizer,
    weights::{Activation, Weights, Words},
};

/// The names of the parts beside the network that guess words: a layer, its norm, and what goes back to the vocabulary,
/// which some files have under another name.
const HEADS: [(&str, &str, &str, &str); 3] = [
    (
        "cls.predictions.transform.dense",
        "cls.predictions.transform.LayerNorm",
        "cls.predictions.decoder",
        "cls.predictions",
    ),
    (
        "vocab_transform",
        "vocab_layer_norm",
        "vocab_projector",
        "vocab_projector",
    ),
    // RoBERTa and MPNet
    (
        "lm_head.dense",
        "lm_head.layer_norm",
        "lm_head.decoder",
        "lm_head",
    ),
];

/// How many pieces of a text are compared with the vocabulary at once: each takes a number for each piece of that.
const AT_ONCE: usize = 16;

/// What compares a piece of a text with the vocabulary.
#[derive(Debug)]
enum Last {
    Own(Linear),
    /// The vectors with which the network starts, and what is added.
    Tied(Array1<f32>),
}

impl Last {
    fn read(weights: &mut Weights, names: [&str; 2]) -> Result<Self, Error> {
        let [name, other] = names;
        if weights.tied.contains(&format!("{name}.weight")) {
            return Ok(Self::Tied(weights.vector(&format!("{name}.bias"))?));
        }
        let has_own = weights.has(&format!("{name}.weight"));
        Linear::read(weights, if has_own { name } else { other }).map(Self::Own)
    }

    /// Whether it takes vectors with `width` numbers, and has one for each of `words`.
    fn fits(&self, width: usize, words: &Array2<f32>) -> bool {
        match self {
            Self::Own(linear) => linear.inputs() == width && linear.outputs() == words.nrows(),
            Self::Tied(bias) => words.dim() == (bias.len(), width),
        }
    }

    fn apply(&self, vectors: &ArrayView2<f32>, words: &Array2<f32>) -> Array2<f32> {
        match self {
            Self::Own(linear) => linear.apply(vectors),
            Self::Tied(bias) => vectors.dot(&words.t()) + bias,
        }
    }
}

/// A model in memory.
#[derive(Debug)]
pub struct Sparse {
    tokenizer: Tokenizer,
    names: HashMap<u32, String>,
    network: Network,
    first: Linear,
    activation: Activation,
    norm: Norm,
    last: Last,
    words: Words,
    /// The bytes of its numbers.
    pub bytes: usize,
}

impl Sparse {
    /// Loads the model that [`crate::package::unpack`] wrote into `dir`, into at most `most` bytes.
    ///
    /// # Errors
    ///
    /// It cannot be read, finds no words, is of a kind that Edgewit does not know, or is too large.
    pub fn load(dir: &Path, config: &Config, most: usize) -> Result<Self, Error> {
        let mut parts = Parts::read(dir, config, most)?;
        let names = parts.tokenizer.names().ok_or_else(Error::no_words)?;
        let (outside, _) = parts.beside();
        let heads = HEADS.map(|(first, norm, last, other)| {
            [first, norm, last, other].map(|name| format!("{outside}{name}"))
        });
        let weights = &mut parts.weights;
        let head = heads
            .iter()
            .find(|[first, ..]| weights.has(&format!("{first}.weight")));
        let (Some([first, norm, last, other]), Some(words)) = (head, weights.head.words) else {
            return Err(Error::model(
                "it does not end as OpenSearch's sparse models do: it is no model that finds words",
            ));
        };
        let sparse = Self {
            first: Linear::read(weights, first)?,
            norm: Norm::read(weights, norm, network::epsilon(weights, config))?,
            last: Last::read(weights, [last, other])?,
            activation: network::activation(weights, config),
            tokenizer: parts.tokenizer,
            names,
            network: parts.network,
            words,
            bytes: parts.bytes,
        };
        let width = sparse.first.outputs();
        let fits = sparse.first.inputs() == sparse.network.width()
            && sparse.norm.fits(width)
            && sparse.last.fits(width, &sparse.network.words);
        if fits {
            Ok(sparse)
        } else {
            Err(Error::misfit())
        }
    }

    /// The words that stand for `text`, or with `is_by_id` their numbers, and how much each says. What is too long is cut
    /// off.
    ///
    /// # Errors
    ///
    /// The tokenizer is that of another model.
    pub fn words(&self, text: &str, is_by_id: bool) -> Result<Vec<(String, f32)>, Error> {
        let mut pieces = self.tokenizer.encode(text);
        pieces.truncate(self.network.most());
        if !self.network.takes(&pieces) {
            return Err(Error::unknown_pieces());
        }
        let vectors = self.network.run(&pieces, &[]);
        let mut vectors = self.first.apply(&vectors.view());
        bend(&mut vectors, self.activation);
        self.norm.apply(&mut vectors);
        // What is below zero says nothing.
        let mut best = Array1::<f32>::zeros(self.network.words.nrows());
        for some in vectors.axis_chunks_iter(Axis(0), AT_ONCE) {
            for row in self.last.apply(&some, &self.network.words).rows() {
                best.zip_mut_with(&row, |best, x| *best = best.max(*x));
            }
        }
        for _ in 0..self.words.logs {
            best.mapv_inplace(f32::ln_1p);
        }
        let known = (0..).zip(&best);
        let known: Vec<_> = known
            .filter_map(|(id, weight)| Some((id, self.names.get(&id)?, *weight)))
            .collect();
        let most = known.iter().fold(0.0_f32, |most, word| most.max(word.2));
        let least = most * self.words.share;
        let found = known.into_iter().filter(|(.., weight)| *weight > least);
        Ok(found
            .map(|(id, name, weight)| (written(id, name, is_by_id), weight))
            .collect())
    }
}

/// How an answer calls a piece.
#[must_use]
pub fn written(id: u32, name: &str, is_by_id: bool) -> String {
    if is_by_id {
        id.to_string()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests;
