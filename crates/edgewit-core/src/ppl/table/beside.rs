//! The commands that read the rows beside each other (ADR 0408): `eventstats`, `trendline`, `addtotals` and `addcoltotals`,
//! and `fillnull`.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::{Table, names::is_of_hit};
use crate::{
    mapping::FieldType,
    ppl::{
        command::{Fill, Totals, Trend},
        illegal, refused,
    },
    sql::{
        SqlError,
        expression::{Bound, Context, Dialect, Expr},
        grouped::{Grouping, Groups},
        kind::Kind,
        parser::{Columns, Select},
    },
};

impl Table {
    /// Each row with the values of the group that `select` puts it in.
    pub(super) fn eventstats(mut self, select: &Select) -> Result<Self, SqlError> {
        let context = Context::new(Dialect::Ppl);
        let field = |name: &str| self.field(name).map(|found| found.kind);
        let Columns::Named(columns) = &select.columns else {
            return Ok(self);
        };
        let wanted = columns.len() - select.group.len();
        for column in &columns[..wanted] {
            if let Expr::Aggregate(aggregate) = column.item.expr()
                && !aggregate.function.is_of_window()
            {
                let name = column.item.name().split('(').next().unwrap_or_default();
                return Err(refused(
                    "CalciteUnsupportedException",
                    format!("Unexpected window function: {}", name.to_lowercase()),
                ));
            }
        }
        let keys = columns[wanted..]
            .iter()
            .map(|column| self.bound(&column.item.expr()))
            .collect::<Result<Vec<_>, _>>()?;
        let grouping = Grouping::new(select, &[], Dialect::Ppl, &field)?.of_rows();
        let mut groups = Groups::default();
        for row in &self.rows {
            grouping.add(&mut groups, &context, &reader(row))?;
        }
        let mut values: HashMap<String, Vec<Value>> = HashMap::new();
        for mut row in grouping.rows(groups, &context)? {
            let key = Value::from(row.split_off(wanted)).to_string();
            values.insert(key, row);
        }
        let mut added: Vec<Vec<Value>> = vec![Vec::new(); wanted];
        for row in &self.rows {
            let key = keys
                .iter()
                .map(|key| key.evaluate(&context, &reader(row)))
                .collect::<Result<Vec<_>, _>>()?;
            // Without `bucket_nullable`, a row without a key is in no group.
            let found = values.get(&Value::from(key).to_string());
            for (at, column) in added.iter_mut().enumerate() {
                column.push(found.map_or(Value::Null, |found| found[at].clone()));
            }
        }
        for (shown, values) in grouping.columns.into_iter().zip(added) {
            self.add(&shown.alias.unwrap_or(shown.name), shown.kind, values);
        }
        Ok(self)
    }

    /// The table without the rows that lack a value of a trend, and each trend's average as a column.
    pub(super) fn trendline(mut self, trends: &[Trend]) -> Result<Self, SqlError> {
        for trend in trends {
            let kind = self.field(&trend.field)?.kind;
            if kind.rank().is_none() {
                return Err(illegal(format!(
                    "Trendline command requires field of number type, but got {} for field '{}'",
                    kind.core(),
                    trend.field
                )));
            }
        }
        let has = |row: &Map<String, Value>, trend: &Trend| {
            row.get(&trend.field).is_some_and(|value| !value.is_null())
        };
        self.rows
            .retain(|row| trends.iter().all(|trend| has(row, trend)));
        let averages: Vec<Vec<Value>> = trends
            .iter()
            .map(|trend| {
                let numbers: Vec<f64> = self
                    .rows
                    .iter()
                    .filter_map(|row| row.get(&trend.field)?.as_f64())
                    .collect();
                averages(trend, &numbers)
            })
            .collect();
        for (trend, averages) in trends.iter().zip(averages) {
            for (row, average) in self.rows.iter_mut().zip(averages) {
                row.insert(trend.name.clone(), average);
            }
            self.set(&trend.name, FieldType::Double);
        }
        Ok(self)
    }

    /// Each missing value filled with that of an expression, of a type that the field's values and it can both have.
    pub(super) fn fillnull(mut self, fill: &Fill) -> Result<Self, SqlError> {
        let each: Vec<(String, &Expr)> = match fill {
            Fill::All(value) => self
                .available
                .iter()
                .map(|field| (field.name.clone(), value))
                .collect(),
            Fill::Each(each) => {
                for (at, (field, _)) in each.iter().enumerate() {
                    if each[..at].iter().any(|(known, _)| known == field) {
                        return Err(illegal("The field list cannot be duplicated in fillnull"));
                    }
                }
                let each = each.iter().map(|(field, value)| (field.clone(), value));
                each.collect()
            }
        };
        let context = Context::new(Dialect::Ppl);
        // Every value reads the row as it was before.
        let mut fills: Vec<(String, Kind, Bound)> = Vec::new();
        for (name, value) in each {
            let bound = self.bound(value)?;
            // A name that the rows do not have is passed over.
            let Ok(field) = self.field(&name) else {
                continue;
            };
            let kind = filled(&name, &field.kind, &bound.kind)?;
            fills.push((name, kind, bound));
        }
        for row in &mut self.rows {
            let values = fills
                .iter()
                .map(|(name, kind, bound)| {
                    let value = match row.get(name) {
                        None | Some(Value::Null) => bound.evaluate(&context, &reader(row))?,
                        Some(value) => value.clone(),
                    };
                    Ok((name.clone(), number(kind, value)))
                })
                .collect::<Result<Vec<_>, SqlError>>()?;
            row.extend(values);
        }
        for (name, kind, _) in fills {
            self.retype(&name, &kind);
        }
        Ok(self)
    }

    /// The sum of each row's numbers as a column, and of each column's as a last row.
    pub(super) fn totals(mut self, totals: &Totals) -> Self {
        let summed: Vec<(String, bool)> = self
            .available
            .iter()
            .filter(|shown| shown.kind.rank().is_some() && !is_of_hit(&shown.name))
            .filter(|shown| totals.fields.is_empty() || totals.fields.contains(&shown.name))
            .map(|shown| (shown.name.clone(), shown.kind.is_whole()))
            .collect();
        let wide = |is_whole: bool| {
            if is_whole {
                FieldType::Long
            } else {
                FieldType::Double
            }
        };
        let sums: Vec<Value> = summed
            .iter()
            .map(|(name, is_whole)| {
                let numbers = self.rows.iter().filter_map(|row| row.get(name));
                sum(numbers.filter(|value| !value.is_null()), *is_whole)
            })
            .collect();
        if let Some(name) = &totals.row
            && !summed.is_empty()
        {
            let is_whole = summed.iter().all(|(_, is_whole)| *is_whole);
            let of_row = |row: &Map<String, Value>| {
                let numbers: Option<Vec<&Value>> = summed
                    .iter()
                    .map(|(name, _)| row.get(name).filter(|value| !value.is_null()))
                    .collect();
                numbers.map_or(Value::Null, |numbers| sum(numbers.into_iter(), is_whole))
            };
            let values = self.rows.iter().map(of_row).collect();
            self.add(name, wide(is_whole), values);
        }
        if !totals.column {
            return self;
        }
        for (name, is_whole) in &summed {
            self.retype(name, &wide(*is_whole).into());
        }
        let mut last: Map<String, Value> = summed
            .iter()
            .map(|(name, _)| name.clone())
            .zip(sums)
            .collect();
        if let Some(label) = &totals.label_field {
            let kind = self.columns.iter().find(|shown| shown.name == *label);
            let is_text = kind.map(|shown| shown.kind.is_string());
            if is_text.is_none() {
                self.add(
                    label,
                    FieldType::Keyword,
                    vec![Value::Null; self.rows.len()],
                );
            }
            if is_text.unwrap_or(true) {
                last.insert(label.clone(), totals.label.clone().into());
            }
        }
        self.rows.push(last);
        self.set_apart_last();
        self
    }
}

/// Reads the fields of `row`.
fn reader(row: &Map<String, Value>) -> impl Fn(&str) -> Value {
    |name| row.get(name).cloned().unwrap_or_default()
}

/// The sum of `numbers`, 0 of none.
fn sum<'a>(numbers: impl Iterator<Item = &'a Value>, is_whole: bool) -> Value {
    if is_whole {
        let numbers = numbers.filter_map(Value::as_i64);
        return numbers.fold(0, i64::wrapping_add).into();
    }
    numbers
        .filter_map(Value::as_f64)
        .fold(0.0, |sum, number| sum + number)
        .into()
}

/// `value` as a number of the type `kind`, where it is a number.
fn number(kind: &Kind, value: Value) -> Value {
    if kind.rank().is_some() && !kind.is_whole() {
        value.as_f64().map_or(value, Value::from)
    } else {
        value
    }
}

/// The type of the field `name`, of the type `field`, once missing values are filled with those of the type `value`.
fn filled(name: &str, field: &Kind, value: &Kind) -> Result<Kind, SqlError> {
    let family = |kind: &Kind| match kind.core() {
        // Dates are texts to the plugin.
        _ if kind.is_string() || kind.is_temporal() => "text",
        _ if kind.rank().is_some() => "number",
        other => other,
    };
    let is_missing = |kind: &Kind| *kind == Kind::Undefined;
    if is_missing(value) || field == value {
        return Ok(field.clone());
    }
    if is_missing(field) {
        return Ok(value.clone());
    }
    if family(field) != family(value) {
        return Err(refused(
            "SemanticCheckException",
            format!(
                "fillnull failed: replacement value type {} is not compatible with field '{name}' (type: {}). The \
                 replacement value type must match the field type.",
                sql_name(value, "CHAR"),
                sql_name(field, "VARCHAR")
            ),
        ));
    }
    Ok(match (field.rank(), value.rank()) {
        (Some(left), Some(right)) if right > left => value.clone(),
        (Some(_), _) => field.clone(),
        _ => FieldType::Keyword.into(),
    })
}

/// The type as Calcite names it, a text as `text`.
pub(super) fn sql_name(kind: &Kind, text: &'static str) -> &'static str {
    match kind.core() {
        "STRING" => text,
        _ if kind.is_temporal() => "VARCHAR",
        "LONG" => "BIGINT",
        "SHORT" => "SMALLINT",
        "BYTE" => "TINYINT",
        "STRUCT" => "MAP",
        other => other,
    }
}

/// The average of each number and those before it, `null` until there are enough of them.
fn averages(trend: &Trend, numbers: &[f64]) -> Vec<Value> {
    let missing = std::iter::repeat_n(Value::Null, (trend.points - 1).min(numbers.len()));
    let weights = |points: usize| {
        (1..=points).map(|weight| u32::try_from(weight).map_or(f64::INFINITY, f64::from))
    };
    let all: f64 = if trend.is_weighted {
        weights(trend.points).sum()
    } else {
        weights(trend.points).next_back().unwrap_or(1.0)
    };
    let average = |window: &[f64]| {
        let sum: f64 = if trend.is_weighted {
            window
                .iter()
                .zip(weights(trend.points))
                .map(|(number, weight)| number * weight)
                .sum()
        } else {
            window.iter().sum()
        };
        Value::from(sum / all)
    };
    missing
        .chain(numbers.windows(trend.points).map(average))
        .collect()
}

#[cfg(test)]
mod tests;
