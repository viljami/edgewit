//! Rows on their own.

use edgewit_forest::{Forest, Plan};
use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Growth, keep, kept, narrow};
use crate::{
    Fault,
    algorithm::Wanted,
    frame::{Cell, Frame, Table},
    parameters::{self, double, whole},
};

/// Where the trees start from: the same rows have the same answers.
const SEED: i64 = 12_345;

/// What a request may say.
#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    growth: Growth,
    /// How many of the rows are learned; all when it is not given.
    learned: Option<i32>,
    /// The score above which a row is an anomaly.
    threshold: f64,
}

impl Given {
    pub(crate) fn read(given: Option<&Value>) -> Result<Self, Fault> {
        let fields = parameters::read(given)?;
        Ok(Self {
            growth: Growth::read(fields)?,
            learned: whole(fields, "training_data_size")?,
            threshold: double(fields, "anomaly_score_threshold")?.unwrap_or(1.0),
        })
    }

    fn show(&self, scores: impl Iterator<Item = f64>) -> Frame {
        let row = |score| {
            vec![
                Cell::Number("DOUBLE", score),
                Cell::Bool(score > self.threshold),
            ]
        };
        Frame {
            columns: vec![
                ("score".to_owned(), "DOUBLE"),
                ("anomalous".to_owned(), "BOOLEAN"),
            ],
            rows: scores.map(row).collect(),
        }
    }
}

/// A forest that learned rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    columns: Vec<String>,
    forest: String,
}

impl Batch {
    /// Learns the rows of `table` one after the other, and gives how unusual each was when it came.
    pub(crate) fn learn(
        table: &Table,
        given: &Given,
        wanted: Wanted,
    ) -> Result<(Self, Frame), Fault> {
        given.growth.check()?;
        table.check_size()?;
        let growth = &given.growth;
        let sample: f64 = growth.sample.into();
        let mut forest = Forest::new(&Plan {
            size: table.names.len(),
            step: table.names.len(),
            trees: growth.trees.as_(),
            sample: growth.sample.as_(),
            decay: 1.0 / (10.0 * sample),
            first: 1.0,
            ready_after: growth.after.as_(),
            seed: SEED,
        });
        let learned = given.learned.map_or(usize::MAX, |rows| rows.max(0).as_());
        let mut scores = Vec::with_capacity(table.rows.len());
        for (at, row) in table.rows.iter().enumerate() {
            if !wanted() {
                break;
            }
            let row = narrow(row);
            scores.push(forest.score(&row));
            if at < learned {
                forest.update(&row, false);
            }
        }
        forest.rest();
        let model = Self {
            columns: table.names.clone(),
            forest: keep(&forest)?,
        };
        Ok((model, given.show(scores.into_iter())))
    }

    pub(crate) fn predict(&self, table: &Table, given: &Given) -> Result<Frame, Fault> {
        table.check_size()?;
        let places = table.like(&self.columns)?;
        let mut forest: Forest = kept(&self.forest)?;
        forest.wake();
        let rows = table.rows.iter();
        let rows = rows.map(|row| places.iter().map(|at| row[*at]).collect::<Vec<f64>>());
        Ok(given.show(rows.map(|row| forest.score(&narrow(&row)))))
    }
}
