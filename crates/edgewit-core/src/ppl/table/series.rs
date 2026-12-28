//! `xyseries` (ADR 0416): the rows of a long table as a wide one, a column for each value that is named.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use serde_json::{Map, Value};

use super::{Table, column, names::written};
use crate::{
    ppl::{command::Series, illegal},
    sql::{
        SqlError,
        grouped::{compare, compare_values},
        rows::Column,
    },
};

impl Table {
    pub(super) fn series(self, series: &Series) -> Result<Self, SqlError> {
        let row = self.field(&series.row)?;
        let by = self.field(&series.column)?;
        if matches!(by.kind.core(), "ARRAY" | "STRUCT") {
            return Err(illegal(format!(
                "xyseries y-name-field must be a scalar type, got: {}",
                by.kind.core()
            )));
        }
        let mut shown: Vec<&String> = Vec::new();
        for value in &series.shown {
            if !shown.contains(&value) {
                shown.push(value);
            }
        }
        let mut columns: Vec<Column> = vec![column(row.name.clone(), row.kind)];
        // The column of each field for each value.
        let mut places: HashMap<(&str, &str), String> = HashMap::new();
        for name in &series.values {
            let kind = self.field(name)?.kind;
            for value in &shown {
                let shown = series.format.replace("$AGG$", name).replace("$VAL$", value);
                columns.push(column(shown.clone(), kind.clone()));
                places.insert((name, value), shown);
            }
        }
        let mut names = HashSet::new();
        if let Some(twice) = columns.iter().find(|column| !names.insert(&column.name)) {
            return Err(illegal(format!(
                "xyseries produced duplicate output column name '{}'. Use a format template containing both $AGG$ and $VAL$ so \
                 column names are unique.",
                twice.name
            )));
        }
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut rows: Vec<Map<String, Value>> = Vec::new();
        for found in &self.rows {
            let of = found.get(&series.row).cloned().unwrap_or_default();
            let next = rows.len();
            let place = *at.entry(of.to_string()).or_insert(next);
            if place == next {
                rows.push(Map::from_iter([(series.row.clone(), of)]));
            }
            let Some(Value::String(by)) = found.get(&series.column).map(written) else {
                continue;
            };
            for name in &series.values {
                let value = found.get(name).filter(|value| !value.is_null());
                let (Some(value), Some(column)) =
                    (value, places.get(&(name.as_str(), by.as_str())))
                else {
                    continue;
                };
                let kept = rows[place].entry(column.clone()).or_insert(Value::Null);
                if kept.is_null() || compare(value, kept).is_some_and(Ordering::is_gt) {
                    kept.clone_from(value);
                }
            }
        }
        let of = |row: &Map<String, Value>| row.get(&series.row).cloned().unwrap_or_default();
        rows.sort_by(|left, right| compare_values((&of(left), &of(right)), true, false));
        let rows = rows.into_iter().map(|mut row| {
            let values = columns.iter().map(|column| row.remove(&column.name));
            values.map(Option::unwrap_or_default).collect()
        });
        let rows = rows.collect();
        Ok(Self::of_groups(columns, rows))
    }
}

#[cfg(test)]
mod tests;
