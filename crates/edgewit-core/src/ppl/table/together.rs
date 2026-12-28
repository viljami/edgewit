//! Rows of several searches one after another or side by side (ADR 0409): `append`, `appendcol`, `appendpipe`,
//! `multisearch` and `union`. Columns are the same where their names are.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::{Column, Table, beside::sql_name, names::is_of_hit};
use crate::{
    breaker,
    mapping::FieldType,
    ppl::{command::Command, illegal},
    sql::{SqlError, expression::Expr, kind::Kind, parser::Order},
};

/// The column that `multisearch` sorts by.
const TIMESTAMP: &str = "@timestamp";

/// What becomes of columns with one name and different types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Types {
    /// They cannot be one.
    Same,
    /// The column takes a type that holds the values of all.
    Wider,
}

fn clash(name: &str, left: &Kind, right: &Kind) -> SqlError {
    let [left, right] = [left, right].map(|kind| sql_name(kind, "VARCHAR"));
    illegal(format!(
        "Unable to process column '{name}' due to incompatible types: '{left}' and '{right}'"
    ))
}

/// The type that holds the values of the types `left` and `right` of the column `name`: of two numbers the wider one,
/// else a text.
pub(super) fn wider(name: &str, left: &Kind, right: &Kind) -> Result<Kind, SqlError> {
    if left.core() == right.core() {
        return Ok(left.clone());
    }
    if let (Some(before), Some(after)) = (left.rank(), right.rank()) {
        return Ok(if before < after { right } else { left }.clone());
    }
    let is_whole = |kind: &Kind| ["STRUCT", "ARRAY"].contains(&kind.core());
    if is_whole(left) || is_whole(right) {
        return Err(clash(name, left, right));
    }
    Ok(FieldType::Keyword.into())
}

/// `value`, of a column of the type `from`, in one of the type `to`, which holds it.
pub(super) fn widened(value: Value, from: &Kind, to: &Kind) -> Value {
    if from.core() == to.core() || value.is_null() || value.is_string() {
        return value;
    }
    if let Value::Array(items) = value {
        let items = items.into_iter();
        return items.map(|item| widened(item, from, to)).collect();
    }
    if to.is_string() {
        return match value {
            Value::Bool(value) => if value { "TRUE" } else { "FALSE" }.into(),
            other => other.to_string().into(),
        };
    }
    if to.rank().is_some() && !to.is_whole() {
        return value.as_f64().into();
    }
    value
}

impl Table {
    /// A table without columns and rows.
    #[must_use]
    pub fn empty() -> Self {
        Self::of_groups(Vec::new(), Vec::new())
    }

    /// The table with the rows of `more` after its own. Both have the same columns.
    #[must_use]
    pub fn then(mut self, more: Self) -> Self {
        self.rows.extend(more.rows);
        self
    }

    /// How many rows there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Keeps the first `most` rows.
    pub fn cut(&mut self, most: u64) {
        self.rows
            .truncate(usize::try_from(most).unwrap_or(usize::MAX));
    }

    /// About how many bytes the rows keep.
    #[must_use]
    pub fn size(&self) -> usize {
        self.rows.iter().map(size_of_row).sum()
    }

    /// The table after `command` with the tables `found` of its searches.
    pub(super) fn together(self, command: &Command, found: Vec<Self>) -> Result<Self, SqlError> {
        match command {
            Command::Append(_) | Command::AppendPipe(_) => self.followed(found, Types::Same),
            Command::Union { most, .. } => {
                let mut table = self.followed(found, Types::Wider)?;
                if let Some(most) = most {
                    table.cut(*most);
                }
                Ok(table)
            }
            Command::Multisearch(_) => {
                let table = self.followed(found, Types::Same)?;
                if table.columns.iter().all(|shown| shown.name != TIMESTAMP) {
                    return Ok(table);
                }
                table.sort(&[Order {
                    field: TIMESTAMP.to_owned(),
                    expr: Expr::Field(TIMESTAMP.to_owned()),
                    ascending: false,
                    nulls_first: true,
                }])
            }
            Command::AppendColumns { replaces, .. } => self.beside(found, *replaces),
            Command::Join(join) => self.joined(join, found),
            Command::Graph(graph) => self.reaching(graph, &found),
            Command::Lookup(lookup) => self.looked_up(lookup, found),
            _ => Ok(self),
        }
    }

    /// The rows of the tables `found` after these.
    fn followed(self, found: Vec<Self>, types: Types) -> Result<Self, SqlError> {
        let mut table = self;
        table.unordered();
        for mut next in found {
            next.unordered();
            let (before, after) = (table.available.clone(), next.available.clone());
            let mut kinds: Vec<Column> = before.clone();
            for shown in &after {
                match kinds.iter_mut().find(|known| known.name == shown.name) {
                    None => kinds.push(shown.clone()),
                    Some(known) => known.kind = types.of(&shown.name, &known.kind, &shown.kind)?,
                }
            }
            table.retyped(&kinds);
            next.retyped(&kinds);
            for (own, more) in [
                (&mut table.columns, next.columns),
                (&mut table.available, next.available),
            ] {
                for shown in more {
                    if own.iter().all(|known| known.name != shown.name) {
                        own.push(shown);
                    }
                }
            }
            table.rows.extend(next.rows);
        }
        Ok(table)
    }

    /// Gives each field the type that `kinds` has for it, and its values that type.
    fn retyped(&mut self, kinds: &[Column]) {
        let own = std::mem::take(&mut self.available);
        for field in &own {
            let Some(to) = kinds.iter().find(|known| known.name == field.name) else {
                continue;
            };
            if to.kind.core() != field.kind.core() {
                for value in self
                    .rows
                    .iter_mut()
                    .filter_map(|row| row.get_mut(&field.name))
                {
                    *value = widened(value.take(), &field.kind, &to.kind);
                }
            }
        }
        self.available = own;
        for field in kinds {
            self.retype(&field.name, &field.kind);
        }
    }

    /// The columns of the first of `found` beside these, row by row: those with a new name, and where `replaces` is set the
    /// others in place of these.
    fn beside(mut self, found: Vec<Self>, replaces: bool) -> Result<Self, SqlError> {
        self.unordered();
        let Some(mut other) = found.into_iter().next() else {
            return Ok(self);
        };
        other.unordered();
        let is_known = |field: &Column| self.available.iter().any(|own| own.name == field.name);
        let (known, new): (Vec<Column>, Vec<Column>) = std::mem::take(&mut other.available)
            .into_iter()
            .filter(|field| !is_of_hit(&field.name))
            .partition(is_known);
        if replaces {
            for field in known {
                let own = self.field(&field.name)?.kind;
                let kind = wider(&field.name, &own, &field.kind)?;
                let mut others = other.rows.iter_mut();
                for row in &mut self.rows {
                    let value = if let Some(other) = others.next() {
                        let value = other.remove(&field.name).unwrap_or_default();
                        widened(value, &field.kind, &kind)
                    } else {
                        widened(row.remove(&field.name).unwrap_or_default(), &own, &kind)
                    };
                    row.insert(field.name.clone(), value);
                }
                self.retype(&field.name, &kind);
            }
        }
        let is_new = |shown: &Column| new.iter().any(|field| field.name == shown.name);
        self.columns
            .extend(other.columns.into_iter().filter(is_new));
        let mut more = other.rows.into_iter();
        for (row, values) in self.rows.iter_mut().zip(&mut more) {
            row.extend(only(values, &new));
        }
        self.rows.extend(more.map(|values| only(values, &new)));
        self.available.extend(new);
        Ok(self)
    }

    /// The rows without an order that was asked for, and without what commands took away.
    pub(super) fn unordered(&mut self) {
        self.prune();
        self.ordered = false;
    }

    /// Lets go of the values that no command can name any more, and of the rows' ranks.
    pub fn prune(&mut self) {
        let names: HashSet<&str> = self
            .available
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        for row in &mut self.rows {
            row.retain(|name, _| names.contains(name.as_str()));
        }
    }
}

impl Types {
    /// The type of the column `name` of the types `left` and `right`.
    fn of(self, name: &str, left: &Kind, right: &Kind) -> Result<Kind, SqlError> {
        if self == Self::Same && sql_name(left, "VARCHAR") != sql_name(right, "VARCHAR") {
            return Err(clash(name, left, right));
        }
        wider(name, left, right)
    }
}

/// About how many bytes `row` keeps.
pub(super) fn size_of_row(row: &Map<String, Value>) -> usize {
    breaker::size_of_map(row)
}

/// The values of `fields` in `row`.
fn only(mut row: Map<String, Value>, fields: &[Column]) -> Map<String, Value> {
    let values = fields.iter().filter_map(|field| {
        let value = row.remove(&field.name)?;
        Some((field.name.clone(), value))
    });
    values.collect()
}

#[cfg(test)]
mod tests;
