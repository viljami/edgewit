//! `kmeans`, `ad` and `ml` (ADR 0484): what an algorithm learns from the rows, beside them.

use std::collections::HashMap;

use edgewit_learn::frame::{Cell, Frame};
use serde_json::{Map, Value};

use super::Table;
use crate::{
    learning,
    ppl::{
        command::{Action, Learn},
        failed, illegal,
    },
    sql::{
        SqlError,
        expression::{Dialect, millis},
        memory,
        rows::Column,
    },
    stop,
};

/// About how many bytes a value takes in the rows that an algorithm reads, and in its numbers.
const CELL: usize = size_of::<Cell>() + size_of::<f64>();

/// The rows of a table that are learned from together.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    rows: Vec<Map<String, Value>>,
    pub frame: Frame,
}

/// The type of `kind`, by its name in the plugin's errors, among those of the algorithms.
fn type_of(kind: &str) -> &'static str {
    match kind {
        "BYTE" | "SHORT" => "SHORT",
        "INTEGER" => "INTEGER",
        "LONG" => "LONG",
        "FLOAT" => "FLOAT",
        "DOUBLE" => "DOUBLE",
        "BOOLEAN" => "BOOLEAN",
        _ => "STRING",
    }
}

/// The `value` of `column`, of which `is_time` says that it is when the row was.
fn cell(column: &Column, value: &Value, is_time: bool) -> Result<Cell, SqlError> {
    let kind = type_of(column.kind.core());
    Ok(match value {
        Value::Bool(flag) => Cell::Bool(*flag),
        Value::String(text) => {
            match millis(text).filter(|_| is_time && column.kind.is_temporal()) {
                Some(time) => Cell::Whole("LONG", time),
                None => Cell::Text(text.clone()),
            }
        }
        Value::Number(number) => match number.as_i64() {
            Some(whole) if matches!(kind, "SHORT" | "INTEGER" | "LONG") => Cell::Whole(kind, whole),
            _ => Cell::Number("DOUBLE", number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::Null | Value::Array(_) | Value::Object(_) => {
            return Err(illegal(format!(
                "The field [{}] of the type [{}] is nothing to learn from: choose others with [fields]",
                column.name,
                column.kind.core()
            )));
        }
    })
}

impl Table {
    /// The rows to learn from, without those that lack one of the shown values, those of each category for themselves.
    ///
    /// # Errors
    ///
    /// The rows have no such category or time, a value is a list or an object, or there is no memory for them.
    pub fn read_by(self, learn: &Learn) -> Result<(Vec<Column>, Vec<Group>), SqlError> {
        let time = learn.parameters.times().map(|times| times.field.as_str());
        for name in time.into_iter().chain(learn.category.as_deref()) {
            self.field(name)?;
        }
        let category = learn.category.as_deref();
        let read: Vec<&Column> = self
            .columns
            .iter()
            .filter(|column| Some(column.name.as_str()) != category)
            .collect();
        let head: Vec<(String, &'static str)> = read
            .iter()
            .map(|column| (column.name.clone(), type_of(column.kind.core())))
            .collect();
        let bytes = self.rows.len().saturating_mul(read.len()) * CELL;
        let _held = memory::hold(bytes, "ppl", Dialect::Ppl)?;
        let mut groups: Vec<Group> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        for mut row in self.rows {
            row.retain(|name, value| {
                !value.is_null() && self.columns.iter().any(|column| column.name == *name)
            });
            if row.len() < self.columns.len() {
                continue;
            }
            let cells = read.iter().map(|column| {
                let is_time = Some(column.name.as_str()) == time;
                cell(column, &row[&column.name], is_time)
            });
            let cells = cells.collect::<Result<Vec<_>, _>>()?;
            let next = groups.len();
            let of = category.map(|name| row[name].to_string());
            let at = *places.entry(of.unwrap_or_default()).or_insert(next);
            if at == next {
                let frame = Frame {
                    columns: head.clone(),
                    rows: Vec::new(),
                };
                groups.push(Group {
                    rows: Vec::new(),
                    frame,
                });
            }
            groups[at].rows.push(row);
            groups[at].frame.rows.push(cells);
        }
        for group in &mut groups {
            learning::dated(&mut group.frame, &learn.parameters).map_err(failed)?;
        }
        Ok((self.columns, groups))
    }

    /// The table of `groups` with the shown `columns` and, beside each row, what was `said` about it. A column that the
    /// rows have keeps its values.
    #[must_use]
    pub fn with_said(
        (mut columns, groups): (Vec<Column>, Vec<Group>),
        learn: &Learn,
        said: Vec<Frame>,
    ) -> Self {
        let made: Vec<Column> = learn
            .made()
            .into_iter()
            .filter(|made| columns.iter().all(|column| column.name != made.name))
            .collect();
        let mut rows = Vec::new();
        for (group, said) in groups.into_iter().zip(said) {
            let places: Vec<(usize, &str)> = said
                .columns
                .iter()
                .enumerate()
                .filter(|(_, (name, _))| made.iter().any(|made| made.name == *name))
                .map(|(at, (name, _))| (at, name.as_str()))
                .collect();
            for (mut row, cells) in group.rows.into_iter().zip(&said.rows) {
                for (at, name) in &places {
                    let value = cells.get(*at).map(Cell::value);
                    row.insert((*name).to_owned(), value.unwrap_or_default());
                }
                rows.push(row);
            }
        }
        columns.extend(made);
        Self {
            rows,
            ..Self::of_groups(columns, Vec::new())
        }
    }

    /// What the rows teach about themselves. Without rows, or for a model that the server has to keep or to find, only the
    /// columns of the answer.
    pub(super) fn learned(self, learn: &Learn) -> Result<Self, SqlError> {
        if matches!(learn.action, Action::Train { .. }) {
            return Ok(Self::of_groups(learn.made(), Vec::new()));
        }
        let (columns, groups) = self.read_by(learn)?;
        if learn.action != Action::Both {
            return Ok(Self::with_said((columns, Vec::new()), learn, Vec::new()));
        }
        let mut said = Vec::with_capacity(groups.len());
        for group in &groups {
            let learned = learn
                .parameters
                .train_and_predict(&group.frame, &|| !stop::now());
            memory::check(Dialect::Ppl)?;
            said.push(learned.map_err(failed)?);
        }
        Ok(Self::with_said((columns, groups), learn, said))
    }
}

#[cfg(test)]
mod tests;
