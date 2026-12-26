//! Models that [RankLib](https://sourceforge.net/p/lemur/wiki/RankLib/) writes: a text whose first line is the name of the
//! algorithm, whose other lines with a `#` are comments, and whose features have numbers from 1.

use num_traits::AsPrimitive;

use super::trees::{Left, Trees};
use crate::Refusal;
use network::Network;

mod ensemble;
mod network;

/// A model of `RankLib`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Learned {
    name: &'static str,
    form: Form,
}

#[derive(Debug, Clone, PartialEq)]
enum Form {
    /// The sum of some features, each times its weight, and a constant.
    Weights(Vec<(usize, f64)>, f64),
    /// The sum of the weights of the features that are over a threshold.
    Over(Vec<Over>),
    Trees(Trees),
    /// The mean of what some groups of trees say.
    Mean(Vec<Trees>),
    Network(Network),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Over {
    feature: usize,
    threshold: f64,
    weight: f64,
}

/// The names of the algorithms.
const NAMES: [&str; 10] = [
    "MART",
    "LambdaMART",
    "Random Forests",
    "Coordinate Ascent",
    "AdaRank",
    "Linear Regression",
    "RankBoost",
    "RankNet",
    "LambdaRank",
    "ListNet",
];

fn wrong(what: &str) -> Refusal {
    Refusal::new("rank_lib_error", format!("Error in model loading: {what}"))
}

/// The number that `text` is.
fn number<T: std::str::FromStr>(text: &str) -> Result<T, Refusal> {
    let text = text.trim();
    let number = text.parse();
    number.map_err(|_| wrong(&format!("[{text}] is not a number that can be here")))
}

/// The place in the set of the feature with the number `text`, of `size` that there are.
fn feature(text: &str, size: usize) -> Result<usize, Refusal> {
    let id: usize = number(text)?;
    if (1..=size).contains(&id) {
        return Ok(id - 1);
    }
    Err(wrong(&format!(
        "it uses the feature {id}, but the set has {size}, which count from 1"
    )))
}

impl Learned {
    /// Reads the model `text`, over `size` features.
    pub fn parse(text: &str, size: usize) -> Result<Self, Refusal> {
        let first = text.lines().next().unwrap_or_default().replace("## ", "");
        let first = first.trim();
        let name = NAMES
            .into_iter()
            .find(|name| name.eq_ignore_ascii_case(first));
        let name = name.ok_or_else(|| wrong(&format!("[{first}] is no algorithm of RankLib")))?;
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        let form = match name {
            "MART" | "LambdaMART" => {
                let mut all = ensemble::parse(&lines.concat(), size)?;
                match (all.pop(), all.is_empty()) {
                    (Some(trees), true) => Form::Trees(trees),
                    _ => return Err(wrong("it needs one <ensemble>")),
                }
            }
            "Random Forests" => Form::Mean(ensemble::parse(&lines.concat(), size)?),
            "RankNet" | "LambdaRank" | "ListNet" => Form::Network(Network::parse(&lines, size)?),
            _ => {
                let line = lines.first().ok_or_else(|| wrong("it has no weights"))?;
                // What comes after a # describes the line.
                let line = line.rsplit_once('#').map_or(*line, |(line, _)| line);
                if name == "RankBoost" {
                    over(line, size)?
                } else {
                    weights(line, size, name == "Linear Regression")?
                }
            }
        };
        Ok(Self { name, form })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The score of a document whose features have the scores `features`, none of which is missing.
    pub fn score(&self, features: &[f32]) -> f32 {
        let value = |place: usize| f64::from(features[place]);
        match &self.form {
            Form::Weights(weights, constant) => {
                let parts = weights.iter();
                let sum = parts.fold(*constant, |sum, (place, weight)| {
                    sum + weight * value(*place)
                });
                sum.as_()
            }
            Form::Over(parts) => {
                let over = parts
                    .iter()
                    .filter(|part| value(part.feature) > part.threshold);
                over.fold(0.0, |sum, part| sum + part.weight).as_()
            }
            Form::Trees(trees) => trees.sum(features),
            Form::Mean(groups) => {
                let sum: f64 = groups
                    .iter()
                    .map(|trees| f64::from(trees.sum(features)))
                    .sum();
                (sum / AsPrimitive::<f64>::as_(groups.len())).as_()
            }
            Form::Network(network) => network.answer(value).as_(),
        }
    }
}

/// Reads `1:0.5 2:0.25`. With `has_constant`, the feature 0 is one.
fn weights(line: &str, size: usize, has_constant: bool) -> Result<Form, Refusal> {
    let mut weights = Vec::new();
    let mut constant = 0.0;
    for part in line.split_whitespace() {
        let (id, weight) = part
            .split_once(':')
            .ok_or_else(|| wrong(&format!("[{part}] is not a feature with a weight")))?;
        let weight = number(weight)?;
        if has_constant && id == "0" {
            constant = weight;
        } else {
            weights.push((feature(id, size)?, weight));
        }
    }
    Ok(Form::Weights(weights, constant))
}

/// Reads `1:3.5:0.5`, the number of a feature, a threshold and a weight.
fn over(line: &str, size: usize) -> Result<Form, Refusal> {
    let parts = line.split_whitespace().map(|part| {
        let mut fields = part.split(':');
        match (fields.next(), fields.next(), fields.next()) {
            (Some(id), Some(threshold), Some(weight)) => Ok(Over {
                feature: feature(id, size)?,
                threshold: number(threshold)?,
                weight: number(weight)?,
            }),
            _ => Err(wrong(&format!(
                "[{part}] is not a feature with a threshold and a weight"
            ))),
        }
    });
    Ok(Form::Over(parts.collect::<Result<_, _>>()?))
}

/// Trees for which a document at the threshold goes to the left.
fn no_trees() -> Trees {
    Trees::new(Left::UpTo)
}
