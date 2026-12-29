//! Linear regression, which says a number for each row, and logistic regression, which says one of the texts that it
//! learned from.

mod parameters;

use serde::{Deserialize, Serialize};

pub use self::parameters::{Given, Objective};
use crate::{
    Fault,
    algorithm::Wanted,
    frame::{Cell, Frame, Table},
    linear::Weights,
};

/// Which way to go when the truth lies `gap` above what the weights say.
fn towards(objective: Objective, gap: f64) -> f64 {
    let sign = || match gap.total_cmp(&0.0) {
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
        std::cmp::Ordering::Greater => 1.0,
    };
    match objective {
        Objective::Absolute => sign(),
        Objective::Huber if gap.abs() > 5.0 => sign() * 5.0,
        _ => gap,
    }
}

/// A number for each row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Linear {
    target: String,
    weights: Weights,
}

impl Linear {
    pub(crate) fn train(frame: &Frame, given: &Given, wanted: Wanted) -> Result<Self, Fault> {
        let (target, at) = given.target(frame)?;
        let mut table = frame.numbers()?;
        let truths = table.take(at);
        let errors = |truth: &f64, said: Vec<f64>| {
            let gap = |said: f64| towards(given.objective, truth - said);
            said.into_iter().map(gap).collect()
        };
        let weights = Weights::find((&table, truths), 1, &given.search, &errors, wanted)?;
        Ok(Self {
            target: target.to_owned(),
            weights,
        })
    }

    pub(crate) fn predict(&self, table: &Table) -> Result<Frame, Fault> {
        let said = self.weights.say(table)?.into_iter();
        let cell = |said: Vec<f64>| {
            said.into_iter()
                .map(|n| Cell::Number("DOUBLE", n))
                .collect()
        };
        Ok(Frame {
            columns: vec![(self.target.clone(), "DOUBLE")],
            rows: said.map(cell).collect(),
        })
    }
}

/// One of the `labels` for each row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Logistic {
    labels: Vec<String>,
    weights: Weights,
}

/// The share of each output, so that all of them are 1.
fn shares(said: &[f64]) -> Vec<f64> {
    let most = said.iter().copied().fold(f64::MIN, f64::max);
    let parts: Vec<f64> = said.iter().map(|value| (value - most).exp()).collect();
    let all = parts.iter().fold(0.0, |sum, part| sum + part);
    parts.iter().map(|part| part / all).collect()
}

/// The first of the outputs that say the most.
fn highest(said: &[f64]) -> usize {
    let higher = |(best, most): (usize, f64), (at, value): (usize, &f64)| {
        if *value > most {
            (at, *value)
        } else {
            (best, most)
        }
    };
    let (best, _) = said.iter().enumerate().fold((0, f64::NEG_INFINITY), higher);
    best
}

/// How far each output has to go when `truth` is the right one.
fn errors(objective: Objective, truth: usize, mut said: Vec<f64>) -> Vec<f64> {
    if objective == Objective::Hinge {
        said[truth] -= 1.0;
        let best = highest(&said);
        said.fill(0.0);
        if best != truth {
            said[truth] = 1.0;
            said[best] = -1.0;
        }
        return said;
    }
    let mut errors = shares(&said);
    for share in &mut errors {
        *share *= -1.0;
    }
    errors[truth] += 1.0;
    errors
}

impl Logistic {
    pub(crate) fn train(frame: &Frame, given: &Given, wanted: Wanted) -> Result<Self, Fault> {
        let (_, at) = given.target(frame)?;
        let (frame, texts) = frame.without(at)?;
        let mut labels = texts.clone();
        labels.sort_unstable();
        labels.dedup();
        let place = |text: &String| labels.binary_search(text).unwrap_or_default();
        let truths: Vec<usize> = texts.iter().map(place).collect();
        let table = frame.numbers()?;
        let errors = |truth: &usize, said| errors(given.objective, *truth, said);
        let count = labels.len();
        let weights = Weights::find((&table, truths), count, &given.search, &errors, wanted)?;
        Ok(Self { labels, weights })
    }

    pub(crate) fn predict(&self, table: &Table) -> Result<Frame, Fault> {
        let said = self.weights.say(table)?;
        let label = |said: &Vec<f64>| self.labels.get(highest(said)).cloned().unwrap_or_default();
        Ok(Frame {
            columns: vec![("result".to_owned(), "STRING")],
            rows: said
                .iter()
                .map(|said| vec![Cell::Text(label(said))])
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests;
