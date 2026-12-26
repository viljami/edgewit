//! Neural networks of `RankNet`, `LambdaRank` and `ListNet`.

use super::{feature, number, wrong};
use crate::Refusal;

/// How many weights a network has at most.
const MOST: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Network {
    /// The features that go in.
    inputs: Vec<usize>,
    layers: Vec<Layer>,
}

/// The neurons between a layer and the next one.
#[derive(Debug, Clone, PartialEq)]
struct Layer {
    /// For each neuron of the next layer, the weight of each of this one, and at the end that of the constant 1.
    weights: Vec<Vec<f64>>,
}

impl Network {
    /// Reads the features, how many hidden layers there are, how large each is, and then the weights that each neuron gives
    /// the next layer: `layer neuron weight …`. The last neuron of layer 0 is the constant 1, which goes to every layer.
    pub fn parse(lines: &[&str], size: usize) -> Result<Self, Refusal> {
        let mut lines = lines.iter();
        let mut next = || {
            lines
                .next()
                .ok_or_else(|| wrong("the network is not complete"))
        };
        let inputs: Result<Vec<usize>, _> = next()?
            .split_whitespace()
            .map(|id| feature(id, size))
            .collect();
        let inputs = inputs?;
        let hidden: usize = number(next()?)?;
        let mut sizes = vec![inputs.len()];
        for _ in 0..hidden {
            sizes.push(number(next()?)?);
        }
        sizes.push(1);
        let total = sizes.windows(2).try_fold(0_usize, |sum, pair| {
            sum.checked_add(pair[0].checked_add(1)?.checked_mul(pair[1])?)
        });
        if total.is_none_or(|total| total > MOST) {
            return Err(wrong("the network is too large"));
        }
        let layers = sizes.windows(2).map(|pair| Layer {
            weights: vec![vec![0.0; pair[0] + 1]; pair[1]],
        });
        let mut network = Self {
            layers: layers.collect(),
            inputs,
        };
        for line in lines {
            network.weights(line)?;
        }
        Ok(network)
    }

    /// Takes the weights that one neuron gives.
    fn weights(&mut self, line: &str) -> Result<(), Refusal> {
        let mut fields = line.split_whitespace();
        let mut next = || {
            let field = fields.next();
            field.ok_or_else(|| wrong(&format!("[{line}] has not enough numbers")))
        };
        let (layer, neuron): (usize, usize) = (number(next()?)?, number(next()?)?);
        let is_constant = layer == 0 && neuron == self.inputs.len();
        let reached = if is_constant {
            0..self.layers.len()
        } else {
            layer..layer + 1
        };
        let unknown = || wrong(&format!("[{line}] is about a neuron that is not there"));
        for layer in self.layers.get_mut(reached).ok_or_else(unknown)? {
            for weights in &mut layer.weights {
                let own = weights.len() - 1;
                let place = if is_constant { own } else { neuron };
                if place > own || (place == own && !is_constant) {
                    return Err(unknown());
                }
                weights[place] = number(next()?)?;
            }
        }
        Ok(())
    }

    /// What comes out when `value` gives the score of the feature at a place.
    pub fn answer(&self, value: impl Fn(usize) -> f64) -> f64 {
        let mut values: Vec<f64> = self.inputs.iter().map(|place| value(*place)).collect();
        for layer in &self.layers {
            values.push(1.0);
            let sums = layer.weights.iter().map(|weights| {
                let parts = weights.iter().zip(&values);
                parts.fold(0.0, |sum, (weight, value)| sum + value * weight)
            });
            values = sums.map(|sum| 1.0 / (1.0 + (-sum).exp())).collect();
        }
        values.first().copied().unwrap_or_default()
    }
}
