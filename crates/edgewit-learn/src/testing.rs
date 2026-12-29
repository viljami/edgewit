//! What several tests need.

use edgewit_forest::Random;
use num_traits::AsPrimitive;
use serde_json::Value;

use crate::{
    Fault,
    algorithm::{Algorithm, Parameters, Trained},
    frame::{Cell, Frame, Table},
};

/// `count` rows of `width` numbers in `groups` groups, every 37th of them far away. The number of rows is the seed.
pub fn rows(count: usize, width: usize, groups: usize) -> Table {
    let seed: i64 = count.as_();
    let mut random = Random::new(seed);
    let groups: f64 = groups.as_();
    let mut row = |at: usize| {
        let group = (random.double() * groups).floor();
        let number = |axis: usize| {
            let axis: f64 = (axis + 1).as_();
            let more = random.double() + random.double() + random.double();
            ((group * 7.0 * axis + 2.0 * more) * 1000.0 + 0.5).floor() / 1000.0
        };
        let mut row: Vec<f64> = (0..width).map(number).collect();
        if at % 37 == 36 {
            row[0] += 50.0;
        }
        row
    };
    Table {
        names: (0..width).map(|axis| format!("c{axis}")).collect(),
        rows: (0..count).map(&mut row).collect(),
    }
}

/// What `algorithm` with the parameters `given` says about `frame` while it learns it, and the model.
pub fn learned(
    algorithm: Algorithm,
    given: &Value,
    frame: &Frame,
) -> Result<(Frame, Trained), Fault> {
    let given = Parameters::read(algorithm, Some(given))?;
    let said = given.train_and_predict(frame, &|| true)?;
    Ok((said, given.train(frame, &|| true)?))
}

/// What `model` says about `frame` when the request has the parameters `given`.
pub fn asked(model: &Trained, given: &Value, frame: &Frame) -> Result<Frame, Fault> {
    model.predict(frame, &Parameters::read(model.algorithm(), Some(given))?)
}

/// The values of the column `name`.
pub fn column(frame: &Frame, name: &str) -> Vec<Value> {
    let at = frame.columns.iter().position(|(known, _)| known == name);
    let at = at.unwrap_or_else(|| panic!("no {name}"));
    let shown = frame.show();
    let rows = shown["rows"].as_array().unwrap().iter();
    rows.map(|row| row["values"][at]["value"].clone()).collect()
}

/// A table of numbers.
pub fn frame(names: &[&str], rows: &[&[f64]]) -> Frame {
    let columns = names.iter().map(|name| ((*name).to_owned(), "DOUBLE"));
    let rows = rows.iter().map(|row| {
        row.iter()
            .map(|value| Cell::Number("DOUBLE", *value))
            .collect()
    });
    Frame {
        columns: columns.collect(),
        rows: rows.collect(),
    }
}
