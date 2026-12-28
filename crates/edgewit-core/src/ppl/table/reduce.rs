//! The commands that compute or reduce rows (ADR 0050): `eval`, `stats`, `dedup`, `top` and `rare`.

use std::{cmp::Ordering, collections::BTreeMap};

use serde_json::{Map, Value};

use super::{Table, column};
use crate::{
    breaker,
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr},
        grouped::{self, Grouping, Groups},
        memory::{self, Kept},
        parser::Select,
    },
};

impl Table {
    /// The groups of the rows that `select` asks for.
    pub(super) fn stats(self, select: &Select) -> Result<Self, SqlError> {
        let context = Context::new(Dialect::Ppl);
        let field = |name: &str| self.field(name).map(|found| found.kind);
        let grouping = Grouping::new(select, &[], Dialect::Ppl, &field)?.of_rows();
        let mut groups = Groups::default();
        for row in &self.rows {
            let read = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
            grouping.add(&mut groups, &context, &read)?;
        }
        let rows = grouping.rows(groups, &context)?;
        Ok(Self::of_groups(grouping.columns, rows))
    }

    /// Each field set to its expression's value, row by row. It is shown last, also where it was shown before, as
    /// in OpenSearch.
    pub(super) fn eval(mut self, assignments: &[(String, Expr)]) -> Result<Self, SqlError> {
        let context = Context::new(Dialect::Ppl);
        let mut kept = Kept::default();
        for (name, expr) in assignments {
            let bound = self.bound(expr)?;
            memory::check(Dialect::Ppl)?;
            for row in &mut self.rows {
                let field = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
                let value = match expr {
                    // With every value that the field has.
                    Expr::Field(from) => field(from),
                    _ => bound.evaluate(&context, &field)?,
                };
                kept.grew(breaker::size_of(&value), "eval", Dialect::Ppl)?;
                row.insert(name.clone(), value);
            }
            self.set(name, bound.kind.clone());
        }
        Ok(self)
    }

    /// The first `count` rows of each combination of `fields`' values; rows without one of them go, or with
    /// `keepempty` stay. `consecutive` drops only a row like the one kept before it. Without an order asked for,
    /// the rows come by their values, as OpenSearch's aggregation gives them.
    pub(super) fn dedup(
        mut self,
        count: u64,
        fields: &[String],
        keepempty: bool,
        consecutive: bool,
    ) -> Result<Self, SqlError> {
        for name in fields {
            self.field(name)?;
        }
        let mut seen: BTreeMap<String, u64> = BTreeMap::new();
        let mut last = None;
        let mut kept = Vec::new();
        for row in std::mem::take(&mut self.rows) {
            let values = values_of(&row, fields);
            if values.iter().any(Value::is_null) {
                if keepempty {
                    kept.push(row);
                }
                continue;
            }
            let key = Value::Array(values).to_string();
            if consecutive {
                if last.as_ref() != Some(&key) {
                    last = Some(key);
                    kept.push(row);
                }
                continue;
            }
            let times = seen.entry(key).or_default();
            if *times < count {
                *times += 1;
                kept.push(row);
            }
        }
        if !self.ordered && !consecutive {
            kept.sort_by(|left, right| {
                compare_values(&values_of(left, fields), &values_of(right, fields), true)
            });
        }
        self.rows = kept;
        Ok(self)
    }

    /// The `count` most common combinations of `fields`' values in each group of `by`'s, or with `rare` the least
    /// common, with how many rows have each: groups by their values, ties by theirs.
    pub(super) fn top(
        mut self,
        rare: bool,
        count: u64,
        fields: &[String],
        by: &[String],
    ) -> Result<Self, SqlError> {
        let mut columns = by
            .iter()
            .chain(fields)
            .map(|name| self.field(name))
            .collect::<Result<Vec<_>, _>>()?;
        let names: Vec<String> = columns.iter().map(|shown| shown.name.clone()).collect();
        self.each_value(&names)?;
        let mut counts: BTreeMap<String, (Vec<Value>, u64)> = BTreeMap::new();
        for row in &self.rows {
            let values = values_of(row, &names);
            counts
                .entry(Value::Array(values.clone()).to_string())
                .or_insert((values, 0))
                .1 += 1;
        }
        let mut found: Vec<(Vec<Value>, u64)> = counts.into_values().collect();
        found.sort_by(|(left, left_count), (right, right_count)| {
            let (left_group, left_values) = left.split_at(by.len());
            let (right_group, right_values) = right.split_at(by.len());
            let by_count = if rare {
                left_count.cmp(right_count)
            } else {
                right_count.cmp(left_count)
            };
            compare_values(left_group, right_group, true)
                .then(by_count)
                .then_with(|| compare_values(left_values, right_values, false))
        });
        let mut taken: Vec<(Vec<Value>, u64)> = Vec::new();
        let mut in_group = 0;
        for (values, times) in found {
            let same = taken
                .last()
                .is_some_and(|(before, _)| before[..by.len()] == values[..by.len()]);
            in_group = if same { in_group + 1 } else { 1 };
            if in_group <= count {
                taken.push((values, times));
            }
        }
        columns.push(column("count".to_owned(), FieldType::Long));
        self.rows = taken
            .into_iter()
            .map(|(values, times)| {
                let mut row: Map<String, Value> = names.iter().cloned().zip(values).collect();
                row.insert("count".to_owned(), times.into());
                row
            })
            .collect();
        self.available.clone_from(&columns);
        self.columns = columns;
        self.ordered = true;
        Ok(self)
    }
}

fn values_of(row: &Map<String, Value>, fields: &[String]) -> Vec<Value> {
    fields
        .iter()
        .map(|name| row.get(name).cloned().unwrap_or(Value::Null))
        .collect()
}

/// Values in order, one by one, `null` first or last.
fn compare_values(left: &[Value], right: &[Value], nulls_first: bool) -> Ordering {
    left.iter()
        .zip(right)
        .map(|(left, right)| match (left.is_null(), right.is_null()) {
            (true, true) => Ordering::Equal,
            (true, false) if nulls_first => Ordering::Less,
            (true, false) => Ordering::Greater,
            (false, true) if nulls_first => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => grouped::compare(left, right).unwrap_or(Ordering::Equal),
        })
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

#[cfg(test)]
mod tests;
