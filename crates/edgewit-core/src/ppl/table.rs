//! The rows a PPL query's commands run on after its search (ADR 0048, ADR 0050): each row's values by column name,
//! the columns shown, and the fields the next command may name.

use std::cmp::Ordering;

use serde_json::{Map, Value};

use super::{field_not_found, parser::Command};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    sql::{
        SqlError, catalog,
        expression::{Bound, Context, Dialect, Expr, bind},
        grouped,
        kind::Kind,
        parser::Order,
        rows::{self, Column},
    },
};

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The columns shown, in order.
    pub columns: Vec<Column>,
    /// The fields a command may name: at the source every field, objects and the fields in them; after a command
    /// that picks columns, those columns.
    available: Vec<Column>,
    rows: Vec<Map<String, Value>>,
    /// Whether the rows are in an order a command asked for, which `dedup` keeps.
    ordered: bool,
}

mod reduce;

fn column(name: String, kind: impl Into<Kind>) -> Column {
    Column::plain(name, kind)
}

impl Table {
    /// The rows of the hits' sources: the top-level fields shown, in the plugin's `HashMap` order.
    #[must_use]
    pub fn of_sources(mappings: &Mappings, sources: &[Value]) -> Self {
        let mut flat = Vec::new();
        catalog::flatten(&mappings.properties, "", &mut flat);
        let of_hits = [fields::ID, fields::INDEX, rows::SCORE].map(str::to_owned);
        let available: Vec<Column> = flat
            .into_iter()
            .map(|(name, _)| name)
            .chain(of_hits)
            .filter_map(|name| Column::of_field(name, mappings))
            .collect();
        let columns = rows::every(mappings)
            .into_iter()
            .filter_map(|name| Column::of_field(name, mappings))
            .collect();
        let rows = sources
            .iter()
            .map(|source| {
                available
                    .iter()
                    .filter_map(|field| {
                        let value = rows::value_at(source, &field.path)?;
                        Some((field.name.clone(), rows::cell(&field.kind, value)))
                    })
                    .collect()
            })
            .collect();
        Self {
            columns,
            available,
            rows,
            ordered: false,
        }
    }

    /// The table, with its rows marked as sorted by the search when `ordered`.
    #[must_use]
    pub fn sorted(mut self, ordered: bool) -> Self {
        self.ordered = ordered;
        self
    }

    /// The rows of `stats`: each column under its alias or name.
    #[must_use]
    pub fn of_groups(columns: Vec<Column>, groups: Vec<Vec<Value>>) -> Self {
        let mut named: Vec<Column> = Vec::new();
        for shown in columns {
            let name = shown.alias.unwrap_or(shown.name);
            // A name that is taken gets a number: `k`, `k0`, `k1`.
            let is_free = |name: &String| named.iter().all(|other| other.name != *name);
            let mut numbered = (0..).map(|number| format!("{name}{number}"));
            let name = Some(name.clone())
                .filter(is_free)
                .or_else(|| numbered.find(is_free))
                .unwrap_or(name);
            named.push(column(name, shown.kind));
        }
        let columns = named;
        let rows = groups
            .into_iter()
            .map(|values| {
                columns
                    .iter()
                    .map(|shown| shown.name.clone())
                    .zip(values)
                    .collect()
            })
            .collect();
        Self {
            available: columns.clone(),
            columns,
            rows,
            ordered: true,
        }
    }

    /// The table after `commands`.
    ///
    /// # Errors
    ///
    /// A field the rows do not have, and a value that cannot be computed.
    pub fn apply(mut self, commands: &[Command]) -> Result<Self, SqlError> {
        for command in commands {
            self = self.run(command)?;
        }
        Ok(self)
    }

    fn field(&self, name: &str) -> Result<Column, SqlError> {
        self.available
            .iter()
            .find(|field| field.name == name)
            .cloned()
            .ok_or_else(|| field_not_found(name))
    }

    /// `expr` on the fields a command may name.
    fn bound(&self, expr: &Expr) -> Result<Bound, SqlError> {
        bind(expr, Dialect::Ppl, &|field| {
            self.field(field).map(|found| found.kind)
        })
    }

    fn run(mut self, command: &Command) -> Result<Self, SqlError> {
        match command {
            Command::Where(condition) => {
                let bound = self.bound(condition)?;
                let context = Context::new(Dialect::Ppl);
                let mut kept = Vec::new();
                for row in self.rows {
                    let field = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
                    if bound.is_met(&context, &field)? {
                        kept.push(row);
                    }
                }
                self.rows = kept;
            }
            Command::Fields {
                exclude: false,
                names,
            } => {
                self.columns = names
                    .iter()
                    .map(|name| self.field(name))
                    .collect::<Result<_, _>>()?;
                self.available.clone_from(&self.columns);
            }
            Command::Fields {
                exclude: true,
                names,
            } => {
                for name in names {
                    self.field(name)?;
                }
                let mut kept = Vec::new();
                for shown in &self.columns {
                    if !names.contains(&shown.name) {
                        kept.push(shown.clone());
                    } else if matches!(shown.kind, Kind::Field(FieldType::Object(_))) {
                        // A dropped object leaves the fields in it that are not dropped too, in its place.
                        let prefix = format!("{}.", shown.name);
                        kept.extend(
                            self.available
                                .iter()
                                .filter(|field| {
                                    field.name.starts_with(&prefix)
                                        && !matches!(field.kind, Kind::Field(FieldType::Object(_)))
                                        && !names.contains(&field.name)
                                })
                                .cloned(),
                        );
                    }
                }
                self.columns = kept;
                self.available.clone_from(&self.columns);
            }
            Command::Sort(order) => {
                for by in order {
                    self.field(&by.field)?;
                }
                self.rows
                    .sort_by(|left, right| compare_rows(order, left, right));
                self.ordered = true;
            }
            Command::Head { count, from } => {
                let skip = usize::try_from(*from).unwrap_or(usize::MAX);
                let take = usize::try_from(*count).unwrap_or(usize::MAX);
                self.rows = self.rows.into_iter().skip(skip).take(take).collect();
            }
            Command::Rename(pairs) => {
                for (from, to) in pairs {
                    let found = self.field(from)?;
                    for field in self.available.iter_mut().chain(self.columns.iter_mut()) {
                        if field.name == found.name {
                            to.clone_into(&mut field.name);
                        }
                    }
                    for row in &mut self.rows {
                        if let Some(value) = row.remove(from) {
                            row.insert(to.clone(), value);
                        }
                    }
                }
            }
            Command::Stats(select) => return self.stats(select),
            Command::Eval(assignments) => return self.eval(assignments),
            Command::Dedup {
                count,
                fields,
                keepempty,
                consecutive,
            } => return self.dedup(*count, fields, *keepempty, *consecutive),
            Command::Top {
                rare,
                count,
                fields,
                by,
            } => return self.top(*rare, *count, fields, by),
        }
        Ok(self)
    }

    /// The rows' values in the columns' order.
    #[must_use]
    pub fn rows(&self) -> Vec<Vec<Value>> {
        self.rows
            .iter()
            .map(|row| {
                self.columns
                    .iter()
                    .map(|shown| row.get(&shown.name).cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .collect()
    }
}

/// The order of two rows by `order`.
fn compare_rows(
    order: &[Order],
    left: &Map<String, Value>,
    right: &Map<String, Value>,
) -> Ordering {
    let value =
        |row: &Map<String, Value>, by: &Order| row.get(&by.field).cloned().unwrap_or_default();
    order
        .iter()
        .map(|by| {
            let (left, right) = (value(left, by), value(right, by));
            grouped::compare_values((&left, &right), by.ascending, by.nulls_first)
        })
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

#[cfg(test)]
mod tests;
