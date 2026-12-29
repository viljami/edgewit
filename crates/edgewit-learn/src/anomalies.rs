//! Forests that learn what is usual from rows, and find the rows that are not: `batch_rcf` for rows on their own, and
//! `fit_rcf` for rows that follow each other in time.

mod batch;
mod fit;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use num_traits::AsPrimitive;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

pub use self::{
    batch::{Batch, Given as BatchGiven},
    fit::{Fit, Given as FitGiven},
};
use crate::{Fault, parameters::whole};

/// How many points the trees of a forest may keep together.
const MOST_POINTS: i64 = 65_535;

/// How many letters a forest may take in the list of the models.
const MOST_LETTERS: usize = 2 * 1024 * 1024;

/// The size of a forest.
#[derive(Debug, Clone, PartialEq)]
struct Growth {
    trees: i32,
    /// How many rows each tree keeps.
    sample: i32,
    /// How many rows it takes before the forest says something.
    after: i32,
}

impl Growth {
    fn read(fields: Option<&Map<String, Value>>) -> Result<Self, Fault> {
        Ok(Self {
            trees: whole(fields, "number_of_trees")?.unwrap_or(30),
            sample: whole(fields, "sample_size")?.unwrap_or(256),
            after: whole(fields, "output_after")?.unwrap_or(32),
        })
    }

    fn check(&self) -> Result<(), Fault> {
        let points = i64::from(self.trees) * i64::from(self.sample);
        let faults = [
            (self.trees < 1, "numberOfTrees must be greater than 0"),
            (self.sample < 1, "sampleSize must be greater than 0"),
            (self.after < 1, "outputAfter must be greater than 0"),
            (
                self.after > self.sample,
                "outputAfter must be smaller or equal to sampleSize",
            ),
            (
                points > MOST_POINTS,
                "[number_of_trees] times [sample_size] can be at most 65535",
            ),
        ];
        match faults.into_iter().find(|(is_wrong, _)| *is_wrong) {
            Some((_, why)) => Err(Fault::argument(why)),
            None => Ok(()),
        }
    }
}

/// `learned` as the text that a model keeps.
fn keep<T: Serialize>(learned: &T) -> Result<String, Fault> {
    let bytes = postcard::to_allocvec(learned);
    let bytes = bytes.map_err(|error| Fault::argument(format!("Not kept: {error}")))?;
    let text = STANDARD.encode(bytes);
    if text.len() > MOST_LETTERS {
        return Err(Fault::argument(
            "The model would take more than 2mb: choose a lower [number_of_trees] or [sample_size], or fewer columns",
        ));
    }
    Ok(text)
}

/// What [`keep`] kept.
fn kept<T: DeserializeOwned>(text: &str) -> Result<T, Fault> {
    let bytes = STANDARD.decode(text).ok();
    let learned = bytes.and_then(|bytes| postcard::from_bytes(&bytes).ok());
    learned.ok_or_else(|| Fault::new(500, "illegal_state_exception", "The model cannot be read"))
}

fn narrow(row: &[f64]) -> Vec<f32> {
    row.iter().map(|value| value.as_()).collect()
}

#[cfg(test)]
mod tests;
