//! Tables of rows: `input_data` in a request, the documents that a query finds, and what a model answers.

mod cell;

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

pub use self::cell::Cell;
use crate::{Fault, parameters::token};

/// A table with a kind of value in each column.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// The name and the type of each column.
    pub columns: Vec<(String, &'static str)>,
    pub rows: Vec<Vec<Cell>>,
}

/// The numbers of a frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub names: Vec<String>,
    pub rows: Vec<Vec<f64>>,
}

fn list<'a>(fields: &'a Map<String, Value>, name: &str) -> Result<&'a [Value], Fault> {
    match fields.get(name) {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(other) => Err(Fault::token("START_ARRAY", other)),
    }
}

fn object(value: &Value) -> Result<&Map<String, Value>, Fault> {
    let object = value.as_object();
    object.ok_or_else(|| Fault::token("START_OBJECT", value))
}

fn column(value: &Value) -> Result<(String, &'static str), Fault> {
    let fields = object(value)?;
    let name = fields.get("name").and_then(Value::as_str);
    let name = name.ok_or_else(|| Fault::argument("A column needs a name"))?;
    let kind = fields.get("column_type").and_then(Value::as_str);
    let kind = kind.ok_or_else(|| Fault::argument("A column needs a column_type"))?;
    let kind = kind.to_uppercase();
    let known = cell::KINDS.into_iter().find(|known| *known == kind);
    let known = known.ok_or_else(|| {
        Fault::argument(format!(
            "No enum constant org.opensearch.ml.common.dataframe.ColumnType.{kind}"
        ))
    })?;
    Ok((name.to_owned(), known))
}

fn row(value: &Value) -> Result<Vec<Cell>, Fault> {
    let cells = list(object(value)?, "values")?.iter();
    cells
        .map(|cell| Cell::read(object(cell)?))
        .filter_map(Result::transpose)
        .collect()
}

impl Frame {
    /// The `input_data` of a request.
    ///
    /// # Errors
    ///
    /// It is no table.
    pub fn read(value: &Value) -> Result<Self, Fault> {
        let fields = object(value)?;
        let columns = list(fields, "column_metas")?.iter().map(column);
        let rows = list(fields, "rows")?.iter().map(row);
        Ok(Self {
            columns: columns.collect::<Result<_, _>>()?,
            rows: rows.collect::<Result<_, _>>()?,
        })
    }

    /// The table of these documents: a column for each field of the first one, which the others must have too.
    ///
    /// # Errors
    ///
    /// There is no document, they differ in their fields, or a value is a list or an object.
    pub fn of_documents(documents: &[Value]) -> Result<Self, Fault> {
        let Some(first) = documents.first() else {
            return Err(Fault::argument("No document found"));
        };
        let none = Map::new();
        let first = first.as_object().unwrap_or(&none);
        if first.is_empty() {
            return Err(Fault::argument("columnMetas array is null or empty"));
        }
        let columns = first.iter().map(|(name, value)| {
            let cell = Cell::of(value)?;
            Ok((name.clone(), cell.kind()))
        });
        let columns = columns.collect::<Result<Vec<_>, Fault>>()?;
        let rows = documents.iter().map(|document| {
            let fields = document.as_object().unwrap_or(&none);
            if fields.len() != columns.len() {
                let why = "input item map size is different in the map";
                return Err(Fault::argument(why));
            }
            columns
                .iter()
                .map(|(name, kind)| Self::field(fields, name, kind))
                .collect()
        });
        Ok(Self {
            rows: rows.collect::<Result<_, _>>()?,
            columns,
        })
    }

    fn field(fields: &Map<String, Value>, name: &str, kind: &str) -> Result<Cell, Fault> {
        let value = fields.get(name).ok_or_else(|| {
            Fault::argument(format!(
                "field of input item doesn't exist in columns, filed:{name}"
            ))
        })?;
        let cell = Cell::of(value)?;
        if cell.kind() == kind {
            return Ok(cell);
        }
        let why = "the same field has different data type";
        Err(Fault::argument(why))
    }

    /// The table as answers have it.
    #[must_use]
    pub fn show(&self) -> Value {
        let columns = self
            .columns
            .iter()
            .map(|(name, kind)| json!({"name": name, "column_type": kind}));
        let rows = self.rows.iter().map(|row| {
            let cells: Vec<Value> = row.iter().map(Cell::show).collect();
            json!({ "values": cells })
        });
        json!({
            "column_metas": columns.collect::<Vec<_>>(),
            "rows": rows.collect::<Vec<_>>(),
        })
    }

    /// The numbers of the table, which an algorithm learns from.
    ///
    /// # Errors
    ///
    /// The table is empty, a row has another length than the head, or a value is no number.
    pub fn numbers(&self) -> Result<Table, Fault> {
        if self.rows.is_empty() {
            let why = "Input data frame should not be null or empty";
            return Err(Fault::argument(why));
        }
        let names: Vec<String> = self.columns.iter().map(|(name, _)| name.clone()).collect();
        let rows = self.rows.iter().map(|row| {
            let numbers = row
                .iter()
                .map(Cell::number)
                .collect::<Result<Vec<_>, _>>()?;
            if numbers.len() == names.len() {
                return Ok(numbers);
            }
            Err(lengths(names.len(), numbers.len()))
        });
        let rows = rows.collect::<Result<_, _>>()?;
        if names.iter().collect::<BTreeSet<_>>().len() < names.len() {
            return Err(Fault::argument("Two columns have the same name"));
        }
        Ok(Table { names, rows })
    }
}

impl Frame {
    /// The frame without the column `at`, whose values are given as texts.
    pub(crate) fn without(&self, at: usize) -> Result<(Self, Vec<String>), Fault> {
        let (rest, taken) = self.split(at)?;
        let taken = taken.iter().map(Cell::text);
        Ok((rest, taken.collect::<Result<_, _>>()?))
    }

    /// The frame without the column `at`, and that column.
    pub(crate) fn split(&self, at: usize) -> Result<(Self, Vec<Cell>), Fault> {
        let mut rest = self.clone();
        rest.columns.remove(at);
        let taken = rest.rows.iter_mut().map(|row| {
            if row.len() != self.columns.len() {
                return Err(lengths(self.columns.len(), row.len()));
            }
            Ok(row.remove(at))
        });
        let taken = taken.collect::<Result<_, _>>()?;
        Ok((rest, taken))
    }
}

/// A row that is longer or shorter than the head.
fn lengths(names: usize, values: usize) -> Fault {
    Fault::argument(format!(
        "names.length != values.length, names = {names}, values = {values}"
    ))
}

impl Table {
    /// Takes the column `at` out.
    pub(crate) fn take(&mut self, at: usize) -> Vec<f64> {
        self.names.remove(at);
        self.rows.iter_mut().map(|row| row.remove(at)).collect()
    }

    /// Checks that no value is larger than an algorithm can count with that uses numbers of 32 bits.
    pub(crate) fn check_size(&self) -> Result<(), Fault> {
        let most = f64::from(f32::MAX);
        let mut values = self.rows.iter().flatten();
        match values.find(|value| value.is_nan() || value.abs() > most) {
            Some(value) => Err(Fault::argument(format!(
                "The number [{value}] is too large"
            ))),
            None => Ok(()),
        }
    }

    /// The place of each of `names`, or of the columns as they come when there are as many with other names.
    pub(crate) fn like(&self, names: &[String]) -> Result<Vec<usize>, Fault> {
        let place = |name: &String| self.names.iter().position(|known| known == name);
        if let Some(places) = names.iter().map(place).collect() {
            return Ok(places);
        }
        if self.names.len() == names.len() {
            return Ok((0..names.len()).collect());
        }
        Err(Fault::argument(format!(
            "The model knows [{}], and the rows have [{}]",
            names.join(", "),
            self.names.join(", ")
        )))
    }

    /// Where each of `names` is among the columns.
    pub(crate) fn places(&self, names: &[String]) -> Result<Vec<Option<usize>>, Fault> {
        let place = |name: &String| self.names.iter().position(|known| known == name);
        let places: Vec<Option<usize>> = names.iter().map(place).collect();
        if places.iter().any(Option::is_some) {
            return Ok(places);
        }
        Err(Fault::argument(format!(
            "No features found: the model knows [{}], and the rows have [{}]",
            names.join(", "),
            self.names.join(", ")
        )))
    }
}

/// The class that OpenSearch names for a `value` that is not one of a cell.
fn class(value: &Value) -> &'static str {
    match token(value) {
        "START_ARRAY" => "java.util.ArrayList",
        "START_OBJECT" => "java.util.HashMap",
        _ => "java.math.BigInteger",
    }
}

#[cfg(test)]
mod tests;
