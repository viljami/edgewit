//! The commands that take lists apart and make them (ADR 0414): `expand`, `mvexpand`, `mvcombine` and `nomv`.

use std::{cmp::Ordering, collections::HashMap};

use serde_json::{Map, Value};

use super::{Table, names::written};
use crate::{
    aggs::composite::value_order,
    breaker,
    mapping::{FieldType, Properties},
    ppl::{illegal, refused},
    sql::{
        SqlError,
        expression::Dialect,
        kind::Kind,
        memory::{self, Kept},
    },
};

/// What a command asks for of the field with the list.
pub(super) struct Expansion<'a> {
    pub field: &'a str,
    /// The name of its values.
    pub name: &'a str,
    /// The most values of a list, `None` for all.
    pub most: Option<usize>,
    /// Whether a field that is no list stays as it is.
    pub is_lenient: bool,
}

/// The type of `values`, as the first of them tells it.
fn kind_of<'a>(mut values: impl Iterator<Item = &'a Value>) -> Kind {
    let kind = match values.find(|value| !value.is_null()) {
        Some(Value::Bool(_)) => FieldType::Boolean,
        Some(Value::Number(number)) if number.is_f64() => FieldType::Double,
        Some(Value::Number(_)) => FieldType::Long,
        Some(Value::Object(_)) => FieldType::Object(Properties::default()),
        _ => FieldType::Keyword,
    };
    kind.into()
}

impl Table {
    /// A row for each value of a list, without the rows that have none.
    pub(super) fn expand(mut self, expansion: &Expansion) -> Result<Self, SqlError> {
        let Expansion { field, name, .. } = *expansion;
        let found = self.field(field);
        let kind = match found {
            Err(_) if expansion.is_lenient => {
                return Err(refused(
                    "SemanticCheckException",
                    format!("Field '{field}' not found in the schema"),
                ));
            }
            found => found?.kind,
        };
        if kind.core() != "ARRAY" {
            return if expansion.is_lenient {
                Ok(self)
            } else {
                Err(illegal("UNNEST argument must be a collection"))
            };
        }
        let mut kept = Kept::default();
        let mut rows = Vec::new();
        for mut row in std::mem::take(&mut self.rows) {
            memory::check(Dialect::Ppl)?;
            let values = match row.remove(field) {
                Some(Value::Array(values)) => values,
                None | Some(Value::Null) => continue,
                Some(value) => vec![value],
            };
            let size = breaker::size_of_map(&row);
            for value in values
                .into_iter()
                .take(expansion.most.unwrap_or(usize::MAX))
            {
                kept.grew(size + breaker::size_of(&value), "expand", Dialect::Ppl)?;
                let mut row = row.clone();
                row.insert(name.to_owned(), value);
                rows.push(row);
            }
        }
        let kind = match kind.element() {
            Kind::Undefined | Kind::Field(FieldType::Object(_)) => {
                kind_of(rows.iter().filter_map(|row| row.get(name)))
            }
            kind => kind,
        };
        self.rows = rows;
        if field != name {
            for fields in [&mut self.columns, &mut self.available] {
                fields.retain(|shown| shown.name != field);
            }
        }
        self.set(name, kind);
        self.open(name);
        Ok(self)
    }

    /// The fields in the objects that `name` has, under its name and theirs, where the table does not have them.
    fn open(&mut self, name: &str) {
        let mut names: Vec<String> = Vec::new();
        for row in &self.rows {
            if let Some(Value::Object(inner)) = row.get(name) {
                let new = inner.keys().map(|key| format!("{name}.{key}"));
                let new: Vec<String> = new
                    .filter(|path| !names.contains(path) && !self.has(path))
                    .collect();
                names.extend(new);
            }
        }
        for path in names {
            let key = &path[name.len() + 1..];
            for row in &mut self.rows {
                let value = row.get(name).and_then(|value| value.get(key)).cloned();
                row.insert(path.clone(), value.unwrap_or_default());
            }
            let values = self.rows.iter().filter_map(|row| row.get(&path));
            self.available
                .push(super::column(path.clone(), kind_of(values)));
        }
    }

    /// The columns `names` with a row for each value of a field that has several.
    pub(super) fn each_value(&mut self, names: &[String]) -> Result<(), SqlError> {
        for row in &mut self.rows {
            row.retain(|name, _| names.contains(name));
        }
        for name in names {
            let is_list = self.field(name)?.kind.core() == "ARRAY";
            let has_several = |row: &Map<String, Value>| row.get(name).is_some_and(Value::is_array);
            if is_list || !self.rows.iter().any(has_several) {
                continue;
            }
            let mut kept = Kept::default();
            let mut rows = Vec::new();
            for mut row in std::mem::take(&mut self.rows) {
                let values = match row.remove(name) {
                    Some(Value::Array(values)) => values,
                    value => vec![value.unwrap_or_default()],
                };
                memory::check(Dialect::Ppl)?;
                let size = breaker::size_of_map(&row);
                for value in values {
                    kept.grew(size + breaker::size_of(&value), "top", Dialect::Ppl)?;
                    let mut row = row.clone();
                    row.insert(name.clone(), value);
                    rows.push(row);
                }
            }
            self.rows = rows;
        }
        Ok(())
    }

    /// One row for those that are the same but for the values of `field`, with a list of these, in the order of the others'
    /// values.
    pub(super) fn combine(mut self, field: &str) -> Result<Self, SqlError> {
        let kind = self.field(field)?.kind;
        if kind.core() == "ARRAY" {
            return Err(refused(
                "SemanticCheckException",
                "mvcombine target cannot be an array/multivalue type, but got: ANY ARRAY",
            ));
        }
        let mut kept = Kept::default();
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut rows: Vec<(Map<String, Value>, Vec<Value>)> = Vec::new();
        for mut row in std::mem::take(&mut self.rows) {
            let value = row.remove(field).unwrap_or_default();
            row.retain(|name, _| self.columns.iter().any(|shown| shown.name == *name));
            let others: Vec<Value> = self
                .columns
                .iter()
                .map(|shown| row.get(&shown.name).cloned().unwrap_or_default())
                .collect();
            let key = Value::from(others).to_string();
            kept.grew(breaker::size_of(&value), "mvcombine", Dialect::Ppl)?;
            let next = rows.len();
            let length = key.len();
            let at = *places.entry(key).or_insert(next);
            if at == next {
                kept.grew(length, "mvcombine", Dialect::Ppl)?;
                rows.push((row, Vec::new()));
            }
            match value {
                Value::Null => (),
                Value::Array(values) => rows[at].1.extend(values),
                value => rows[at].1.push(value),
            }
        }
        let others: Vec<&str> = self
            .columns
            .iter()
            .map(|shown| shown.name.as_str())
            .collect();
        rows.sort_by(|(left, _), (right, _)| {
            let orders = others
                .iter()
                .map(|name| value_order(left.get(*name), right.get(*name)));
            orders.fold(Ordering::Equal, Ordering::then)
        });
        self.rows = rows
            .into_iter()
            .map(|(mut row, values)| {
                let list = Some(values).filter(|values| !values.is_empty());
                row.insert(field.to_owned(), list.map_or(Value::Null, Value::from));
                row
            })
            .collect();
        self.available.clone_from(&self.columns);
        if !self.has(field) {
            self.available
                .push(super::column(field.to_owned(), kind.clone()));
            self.columns.clone_from(&self.available);
        }
        self.retype(field, &Kind::list(kind));
        Ok(self)
    }

    /// The texts of the list `field` as one, a line for each.
    pub(super) fn lines(mut self, field: &str) -> Result<Self, SqlError> {
        let kind = self.field(field)?.kind;
        if kind.core() != "ARRAY" {
            return Err(refused(
                "ExpressionEvaluationException",
                format!(
                    "ARRAY_COMPACT function expects {{[ARRAY]}}, but got [{}]",
                    kind.core()
                ),
            ));
        }
        for row in &mut self.rows {
            let values = row.get(field).and_then(Value::as_array);
            let lines: Vec<String> = values
                .into_iter()
                .flatten()
                .filter_map(|value| written(value).as_str().map(str::to_owned))
                .collect();
            row.insert(field.to_owned(), lines.join("\n").into());
        }
        self.set(field, FieldType::Keyword);
        Ok(self)
    }
}

#[cfg(test)]
mod tests;
