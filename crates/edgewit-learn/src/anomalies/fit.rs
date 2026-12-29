//! Rows that follow each other in time.

use edgewit_forest::{Detector, Settings};
use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Growth, keep, kept};
use crate::{
    Fault,
    algorithm::Wanted,
    frame::{Cell, Frame, Table},
    parameters::{self, double, text, whole},
    times::Times,
};

/// What a request may say.
#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    growth: Growth,
    /// How many rows are looked at together.
    together: i32,
    decay: f64,
    /// How often a row may be an anomaly.
    rate: f64,
    times: Times,
}

impl Given {
    pub(crate) fn read(given: Option<&Value>) -> Result<Self, Fault> {
        let fields = parameters::read(given)?;
        let or = |name, default: &str| text(fields, name).unwrap_or_else(|| default.to_owned());
        Ok(Self {
            growth: Growth::read(fields)?,
            together: whole(fields, "shingle_size")?.unwrap_or(8),
            decay: double(fields, "time_decay")?.unwrap_or(0.0001),
            rate: double(fields, "anomaly_rate")?.unwrap_or(0.005),
            times: Times {
                field: or("time_field", "timestamp"),
                format: or("date_format", "yyyy-MM-dd HH:mm:ss"),
                zone: or("time_zone", "UTC"),
            },
        })
    }

    pub(crate) const fn times(&self) -> &Times {
        &self.times
    }

    fn check(&self, width: usize) -> Result<(), Fault> {
        self.growth.check()?;
        if width == 0 || self.together < 1 {
            return Err(Fault::argument("dimensions must be greater than 0"));
        }
        if self.decay < 0.0 {
            let why = "timeDecay must be greater than or equal to 0";
            return Err(Fault::argument(why));
        }
        if self.decay >= 1.0 || !(0.0..1.0).contains(&self.rate) {
            return Err(Fault::argument("incorrect discount parameter"));
        }
        Ok(())
    }

    /// The times of the rows of `frame`, and its other columns.
    fn split(&self, frame: &Frame) -> Result<(Vec<i64>, Table), Fault> {
        let (times, rest) = self.times.take(frame)?;
        let table = rest.numbers()?;
        table.check_size()?;
        Ok((times, table))
    }

    fn show(&self, times: Vec<i64>, said: Vec<(f64, f64)>) -> Frame {
        let rows = times.into_iter().zip(said).map(|(time, (score, grade))| {
            vec![
                Cell::Whole("LONG", time),
                Cell::Number("DOUBLE", score),
                Cell::Number("DOUBLE", grade),
            ]
        });
        Frame {
            columns: vec![
                (self.times.field.clone(), "LONG"),
                ("score".to_owned(), "DOUBLE"),
                ("anomaly_grade".to_owned(), "DOUBLE"),
            ],
            rows: rows.collect(),
        }
    }
}

/// A detector that learned rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fit {
    columns: Vec<String>,
    detector: String,
    /// How many rows were learned.
    rows: usize,
}

/// The score and the grade of each of `rows`, which `detector` learns after as many as there were `before`. Only the
/// order of the rows counts, not how much time is between them.
fn judge(
    detector: &mut Detector,
    rows: impl Iterator<Item = Vec<f64>>,
    before: usize,
) -> Vec<(f64, f64)> {
    let judged = rows.zip(before..).map(|(row, at)| {
        let said = detector.next(at.as_(), &row);
        let grade = said.anomaly.map_or(0.0, |anomaly| anomaly.grade);
        (said.score, grade)
    });
    judged.collect()
}

impl Fit {
    /// Learns the rows of `frame` one after the other, and gives how unusual each was when it came.
    pub(crate) fn learn(
        frame: &Frame,
        given: &Given,
        wanted: Wanted,
    ) -> Result<(Self, Frame), Fault> {
        given.check(frame.columns.len().saturating_sub(1))?;
        let (times, table) = given.split(frame)?;
        let growth = &given.growth;
        let together: usize = given.together.as_();
        let after: usize = growth.after.as_();
        let mut detector = Detector::new(Settings {
            decay: given.decay,
            trees: growth.trees.as_(),
            sample: growth.sample.as_(),
            // The rows that only complete the first point do not count, as in OpenSearch.
            fewest: after + 2 * (together - 1),
            rate: given.rate,
            ..Settings::new(table.names.len(), together)
        });
        let rows = table.rows.into_iter().take_while(|_| wanted());
        let said = judge(&mut detector, rows, 0);
        detector.rest();
        let model = Self {
            columns: table.names,
            detector: keep(&detector)?,
            rows: said.len(),
        };
        Ok((model, given.show(times, said)))
    }

    pub(crate) fn predict(&self, frame: &Frame, given: &Given) -> Result<Frame, Fault> {
        let (times, table) = given.split(frame)?;
        let places = table.like(&self.columns)?;
        let mut detector: Detector = kept(&self.detector)?;
        let rows = table.rows.iter();
        let rows = rows.map(|row| places.iter().map(|at| row[*at]).collect::<Vec<f64>>());
        let said = judge(&mut detector, rows, self.rows);
        Ok(given.show(times, said))
    }
}
