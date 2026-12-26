//! Models that read a question and a text together and say how well the text answers it: cross-encoders.
//! <https://arxiv.org/abs/1901.04085>

use std::path::Path;

use ndarray::Axis;

use crate::{
    Error, Parts,
    config::Config,
    network::{Linear, Network, math::bend},
    tokenizer::Tokenizer,
    weights::Activation,
};

/// How the first layer of a head bends its numbers.
#[derive(Debug, Clone, Copy)]
enum Bend {
    Tanh,
    Like(Activation),
}

/// The names of a head's two layers, and what is between them. `^` is where the network's own parts are.
const HEADS: [(&str, Bend, &str); 5] = [
    // BERT
    ("^pooler.dense", Bend::Tanh, "classifier"),
    // ALBERT
    ("^pooler", Bend::Tanh, "classifier"),
    // DistilBERT
    ("pre_classifier", Bend::Like(Activation::Relu), "classifier"),
    // ELECTRA, before RoBERTa and MPNet, which have the same names
    (
        "electra:classifier.dense",
        Bend::Like(Activation::Gelu),
        "classifier.out_proj",
    ),
    ("classifier.dense", Bend::Tanh, "classifier.out_proj"),
];

/// A model in memory.
#[derive(Debug)]
pub struct Ranker {
    tokenizer: Tokenizer,
    network: Network,
    first: Linear,
    bend: Bend,
    last: Linear,
    is_sigmoid: bool,
    /// The bytes of its numbers.
    pub bytes: usize,
}

impl Ranker {
    /// Loads the model that [`crate::package::unpack`] wrote into `dir`, into at most `most` bytes.
    ///
    /// # Errors
    ///
    /// It cannot be read, does not compare texts, is of a kind that Edgewit does not know, or is too large.
    pub fn load(dir: &Path, config: &Config, most: usize) -> Result<Self, Error> {
        let Parts {
            tokenizer,
            network,
            prefix,
            mut weights,
            bytes,
        } = Parts::read(dir, config, most)?;
        if !tokenizer.takes_pairs() {
            return Err(Error::tokenizer("it does not say how to join two texts"));
        }
        // The head is beside the network: `bert.embeddings` and `classifier`.
        let outside = prefix.strip_suffix('.').unwrap_or(&prefix);
        let (outside, own) = outside
            .rsplit_once('.')
            .map_or(("", outside), |(outside, own)| {
                (&prefix[..=outside.len()], own)
            });
        let named = |name: &str| match name.strip_prefix('^') {
            Some(name) => format!("{prefix}{name}"),
            None => format!("{outside}{name}"),
        };
        let head = HEADS.iter().find_map(|(first, bend, last)| {
            let first = match first.split_once(':') {
                Some((kind, first)) if kind == own => first,
                Some(_) => return None,
                None => first,
            };
            let (first, last) = (named(first), named(last));
            let has = |name: &str| weights.has(&format!("{name}.weight"));
            (has(&first) && has(&last)).then_some((first, *bend, last))
        });
        let (first, bend, last) = head.ok_or_else(|| {
            Error::model("it has no [classifier]: it is no model that compares two texts")
        })?;
        let ranker = Self {
            first: Linear::read(&mut weights, &first)?,
            last: Linear::read(&mut weights, &last)?,
            is_sigmoid: weights.head.is_sigmoid,
            tokenizer,
            network,
            bend,
            bytes,
        };
        if ranker.first.inputs() != ranker.network.width()
            || ranker.first.outputs() != ranker.last.inputs()
        {
            return Err(Error::model("the sizes of its parts do not fit together"));
        }
        Ok(ranker)
    }

    /// How well `text` answers `question`: a number, or several from a model that tells more. What is too long is cut off.
    ///
    /// # Errors
    ///
    /// The tokenizer is that of another model.
    pub fn score(&self, question: &str, text: &str) -> Result<Vec<f32>, Error> {
        let pair = self
            .tokenizer
            .encode_pair(question, text, self.network.most());
        let (pieces, kinds) = pair.unwrap_or_default();
        if !self.network.takes(&pieces) {
            return Err(Error::unknown_pieces());
        }
        let vectors = self.network.run(&pieces, &kinds);
        let mut vector = self.first.apply(&vectors.slice_axis(Axis(0), (..1).into()));
        match self.bend {
            Bend::Tanh => vector.mapv_inplace(f32::tanh),
            Bend::Like(activation) => bend(&mut vector, activation),
        }
        let mut scores = self.last.apply(&vector.view());
        if self.is_sigmoid {
            scores.mapv_inplace(|x| 1.0 / (1.0 + (-x).exp()));
        }
        Ok(scores.into_iter().collect())
    }
}

#[cfg(test)]
mod tests;
