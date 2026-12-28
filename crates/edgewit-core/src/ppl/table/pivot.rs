//! What `chart` and `timechart` make of the groups of a `stats` (ADR 0414): the columns with the greatest sums by their
//! names, the others together, and sums as rates.

use std::{cmp::Ordering, collections::HashMap};

use serde_json::{Map, Value};

use super::{Table, names::written};
use crate::{
    mapping::FieldType,
    ppl::{
        command::{Pivot, Split},
        illegal,
    },
    sql::{
        SqlError,
        expression::{Function, Step},
        grouped::{compare, compare_values},
    },
};

/// The values that go together in a cell: how many, their sum, the least and the greatest.
#[derive(Debug, Default)]
struct Cell {
    count: u32,
    sum: f64,
    least: Value,
    greatest: Value,
}

impl Cell {
    fn add(&mut self, value: &Value) {
        if value.is_null() {
            return;
        }
        if let Some(number) = value.as_f64() {
            self.count += 1;
            self.sum += number;
        }
        let is = |kept: &Value, order| kept.is_null() || compare(value, kept) == Some(order);
        if is(&self.least, Ordering::Less) {
            self.least = value.clone();
        }
        if is(&self.greatest, Ordering::Greater) {
            self.greatest = value.clone();
        }
    }

    /// The value for a column of whole numbers, or of others.
    fn value(self, function: Function, is_whole: bool) -> Value {
        match function {
            Function::Min | Function::Earliest => self.least,
            Function::Max | Function::Latest => self.greatest,
            _ if self.count == 0 => Value::Null,
            Function::Avg => (self.sum / f64::from(self.count)).into(),
            _ if is_whole => num_traits::AsPrimitive::<i64>::as_(self.sum).into(),
            _ => self.sum.into(),
        }
    }
}

impl Table {
    pub(super) fn pivot(self, pivot: &Pivot) -> Result<Self, SqlError> {
        let table = match &pivot.split {
            Some(split) => self.split(split)?,
            None => self,
        };
        Ok(match &pivot.rate {
            Some((seconds, step)) => table.rated(*seconds, step),
            None => table,
        })
    }

    /// The rows, each of a row, a column and a value, with the columns that are left as texts.
    fn split(mut self, split: &Split) -> Result<Self, SqlError> {
        let [row, column, value] = self.columns.as_slice() else {
            return Ok(self);
        };
        let why = match column.kind.core() {
            "STRUCT" => Some("it is an object"),
            "ARRAY" => Some("it holds multiple values"),
            _ => None,
        };
        if let Some(why) = why {
            let name = &column.name;
            return Err(illegal(format!("Cannot chart by [{name}] because {why}.")));
        }
        if split.limit == 0 {
            return Ok(self);
        }
        if value.kind.core() == "ARRAY" {
            let name = &value.name;
            return Err(illegal(format!(
                "Cannot chart [{name}] by [{}]: it is a list.",
                column.name
            )));
        }
        let is_whole = value.kind.is_whole();
        let names = [&row.name, &column.name, &value.name].map(Clone::clone);
        let [row, column, value] = &names;
        let read = |found: &Map<String, Value>, name: &String| {
            found.get(name).cloned().unwrap_or_default()
        };
        let ranks = self.ranks(split, column, value);
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut cells: Vec<(Value, String, Cell)> = Vec::new();
        for found in &self.rows {
            let shown = match written(&read(found, column)) {
                Value::String(name) => {
                    let is_shown = ranks.get(&name).is_some_and(|rank| *rank <= split.limit);
                    if is_shown {
                        Some(name)
                    } else {
                        split.other.clone()
                    }
                }
                _ => split.null.clone(),
            };
            let Some(shown) = shown else {
                continue;
            };
            let row = read(found, row);
            let next = cells.len();
            let key = Value::from(vec![row.clone(), shown.clone().into()]).to_string();
            let at = *places.entry(key).or_insert(next);
            if at == next {
                cells.push((row, shown, Cell::default()));
            }
            cells[at].2.add(&read(found, value));
        }
        cells.sort_by(|(left, name, _), (right, other, _)| {
            compare_values((left, right), true, false).then_with(|| name.cmp(other))
        });
        self.rows = cells
            .into_iter()
            .map(|(at, name, cell)| {
                let value = (value.clone(), cell.value(split.function, is_whole));
                Map::from_iter([(row.clone(), at), (column.clone(), name.into()), value])
            })
            .collect();
        self.retype(column, &FieldType::Keyword.into());
        Ok(self)
    }

    /// The place of each column among all by the sum of its values, from 1; one without a number comes last.
    fn ranks(&self, split: &Split, column: &str, value: &str) -> HashMap<String, i64> {
        let mut sums: HashMap<String, Option<f64>> = HashMap::new();
        for row in &self.rows {
            let Some(Value::String(name)) = row.get(column).map(written) else {
                continue;
            };
            let sum = sums.entry(name).or_default();
            if let Some(number) = row.get(value).and_then(Value::as_f64) {
                *sum.get_or_insert(0.0) += number;
            }
        }
        let mut sums: Vec<(String, Option<f64>)> = sums.into_iter().collect();
        sums.sort_by(|(name, left), (other, right)| {
            let order = match (left, right) {
                (Some(left), Some(right)) if split.is_bottom => left.total_cmp(right),
                (Some(left), Some(right)) => right.total_cmp(left),
                (left, right) => right.is_some().cmp(&left.is_some()),
            };
            order.then_with(|| name.cmp(other))
        });
        sums.into_iter().map(|(name, _)| name).zip(1..).collect()
    }

    /// The sums of the last column as those of so many `seconds`, of rows that are a `step` apart.
    fn rated(mut self, seconds: f64, step: &Step) -> Self {
        let (Some(time), Some(sum)) = (self.columns.first(), self.columns.last()) else {
            return self;
        };
        let (kind, time, sum) = (time.kind.clone(), time.name.clone(), sum.name.clone());
        for row in &mut self.rows {
            let length = row.get(&time).cloned();
            let length = length.and_then(|start| step.length_from(&kind, start));
            let rate = row.get(&sum).and_then(Value::as_f64).zip(length);
            let rate = rate.map(|(sum, millis)| sum * (seconds * 1000.0) / millis);
            row.insert(sum.clone(), rate.into());
        }
        self.retype(&sum, &FieldType::Double.into());
        self
    }
}

#[cfg(test)]
mod tests;
