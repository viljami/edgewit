//! Models that weigh each column and add up, found in small steps: rows come one after the other in random order, and each
//! moves the weights a little towards its truth. The steps, their order and their rounding are those of the Tribuo library
//! that OpenSearch uses, so the models are the same.

mod optimiser;

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use self::optimiser::Optimiser;
pub use self::optimiser::{Decay, Rule};
use crate::{Fault, algorithm::Wanted, frame::Table, shuffle::Splittable};

/// How the weights are found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Search {
    pub rule: Rule,
    /// How often every row is looked at.
    pub epochs: i32,
    /// How many rows make a step.
    pub batch: usize,
    pub seed: u64,
}

/// How much each column counts for each output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Weights {
    /// The columns, by name.
    columns: Vec<String>,
    /// For each output, the weight of each column, and of the constant that every row has.
    outputs: Vec<Vec<f64>>,
}

/// The errors of the outputs for a truth, given what the weights say: how far each has to go.
pub type Errors<'a, T> = &'a dyn Fn(&T, Vec<f64>) -> Vec<f64>;

fn say(outputs: &[Vec<f64>], row: &[f64]) -> Vec<f64> {
    let sum = |weights: &Vec<f64>| {
        let parts = weights
            .iter()
            .zip(row)
            .map(|(weight, value)| weight * value);
        parts.fold(0.0, |sum, part| sum + part)
    };
    outputs.iter().map(sum).collect()
}

fn add(sum: &mut [f64], more: impl IntoIterator<Item = f64>) {
    for (sum, more) in sum.iter_mut().zip(more) {
        *sum += more;
    }
}

impl Weights {
    /// The weights that lead from the rows of `table` to `truths`, one for each row, with `count` outputs.
    pub fn find<T>(
        (table, truths): (&Table, Vec<T>),
        count: usize,
        search: &Search,
        errors: Errors<T>,
        wanted: Wanted,
    ) -> Result<Self, Fault> {
        let mut columns = table.names.clone();
        if columns.is_empty() {
            let why = "Example had duplicate features, invalid features or no features.";
            return Err(Fault::argument(why));
        }
        columns.sort_unstable();
        let places = table.places(&columns)?;
        let rows = table.rows.iter().map(|row| line(&places, row));
        let mut rows: Vec<(Vec<f64>, T)> = rows.zip(truths).collect();
        let width = columns.len() + 1;
        let mut outputs = vec![vec![0.0; width]; count];
        let mut optimiser = Optimiser::new(search.rule, count, width);
        let mut random = Splittable::split_from(search.seed);
        let size: f64 = search.batch.as_();
        for _ in 0..search.epochs {
            random.shuffle(&mut rows);
            for batch in rows.chunks(search.batch.max(1)) {
                if !wanted() {
                    return Ok(Self { columns, outputs });
                }
                let mut changes = vec![vec![0.0; width]; count];
                for (row, truth) in batch {
                    let errors = errors(truth, say(&outputs, row));
                    for (sum, error) in changes.iter_mut().zip(errors) {
                        add(sum, row.iter().map(|value| error * value));
                    }
                }
                if search.batch > 1 {
                    for change in changes.iter_mut().flatten() {
                        *change *= size;
                    }
                }
                let taken: f64 = batch.len().as_();
                optimiser.step(&mut changes, taken / size);
                for (weights, change) in outputs.iter_mut().zip(changes) {
                    add(weights, change);
                }
            }
        }
        if outputs.iter().flatten().all(|weight| weight.is_finite()) {
            return Ok(Self { columns, outputs });
        }
        Err(Fault::argument(
            "The weights grew beyond all numbers: choose a lower [learning_rate], or bring the columns to a smaller scale",
        ))
    }

    /// What each output says about each row of `table`. A column that the table lacks counts as 0.
    pub fn say(&self, table: &Table) -> Result<Vec<Vec<f64>>, Fault> {
        let places = table.places(&self.columns)?;
        let said = |row: &Vec<f64>| say(&self.outputs, &line(&places, row));
        Ok(table.rows.iter().map(said).collect())
    }
}

/// `row` in the order of `places`, with the constant.
fn line(places: &[Option<usize>], row: &[f64]) -> Vec<f64> {
    let known = places.iter().map(|place| place.map_or(0.0, |at| row[at]));
    known.chain([1.0]).collect()
}
