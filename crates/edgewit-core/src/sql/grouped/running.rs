//! The aggregates of each row with those before it (ADR 0414), as PPL's `streamstats` gives them.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use serde_json::{Map, Value};

use super::{Grouping, of_group, part};
use crate::sql::{
    SqlError,
    expression::{Context, Tally},
    memory::{self, Kept},
};

/// How many rows are added up between two looks at whether somebody still waits.
const PACE: usize = 4096;

/// Which rows before it a row is counted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Whether the row itself is one of them.
    pub is_current: bool,
    /// How many of the last rows, `None` for all.
    pub window: Option<usize>,
    /// Whether the window is one of all rows, of which those of the group count, and not one of the group's rows.
    pub is_global: bool,
}

type Row = Map<String, Value>;

/// The rows as they are gone through.
struct Pass<'a> {
    grouping: &'a Grouping,
    context: &'a Context,
    rows: &'a [Row],
    /// How many columns are shown.
    count: usize,
    kept: RefCell<Kept>,
    added: Cell<usize>,
}

impl Grouping {
    /// The values of the first `count` columns for each of `rows`, in their order. With `parts` a row is counted only with
    /// those of the same part.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, and more than the node has memory for.
    pub fn running(
        &self,
        (rows, parts): (&[Row], Option<&[usize]>),
        frame: Frame,
        (count, context): (usize, &Context),
    ) -> Result<Vec<Vec<Value>>, SqlError> {
        let keys = rows
            .iter()
            .map(|row| {
                let read = reader(row);
                let keys = self
                    .keys
                    .iter()
                    .map(|(_, key)| key.evaluate(context, &read));
                keys.collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut numbers: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let through = Pass {
            grouping: self,
            context,
            rows,
            count,
            kept: RefCell::default(),
            added: Cell::new(0),
        };
        let mut running: Vec<Vec<Tally>> = Vec::new();
        let mut table = Vec::with_capacity(rows.len());
        for (at, keys) in keys.iter().enumerate() {
            let text = format!(
                "{}{}",
                parts.map_or(0, |parts| parts[at]),
                Value::from(keys.clone())
            );
            let next = numbers.len();
            let group = *numbers.entry(text).or_insert(next);
            if group == next {
                groups.push(Vec::new());
                running.push(through.none());
            }
            // Without `bucket_nullable`, a row without a key is in no group.
            let is_grouped = match &self.having {
                Some(having) => having.is_met(context, &|name| of_group(keys, &[], name))?,
                None => true,
            };
            if frame.is_current {
                groups[group].push(at);
            }
            let is_apart = parts.is_some();
            let none = through.none();
            let row = match frame.window {
                _ if !is_grouped && is_apart => through.shown(keys, &none)?,
                Some(window) if is_apart || frame.is_global && !keys.is_empty() => {
                    let first = (at + usize::from(frame.is_current)).saturating_sub(window);
                    let own = &groups[group];
                    let from = own.partition_point(|row| *row < first);
                    through.shown(keys, &through.sum(&own[from..])?)?
                }
                _ if !is_grouped => vec![Value::Null; through.count],
                Some(window) => {
                    let own = &groups[group];
                    let from = own.len().saturating_sub(window);
                    through.shown(keys, &through.sum(&own[from..])?)?
                }
                None if frame.is_current => {
                    through.add(&mut running[group], at)?;
                    through.shown(keys, &running[group])?
                }
                None => {
                    let row = through.shown(keys, &running[group])?;
                    through.add(&mut running[group], at)?;
                    row
                }
            };
            if !frame.is_current {
                groups[group].push(at);
            }
            table.push(row);
        }
        Ok(table)
    }
}

impl Pass<'_> {
    /// The tallies of no rows.
    fn none(&self) -> Vec<Tally> {
        self.grouping.calls.iter().map(Tally::new).collect()
    }

    /// Adds the row at `at` to `tallies`.
    fn add(&self, tallies: &mut [Tally], at: usize) -> Result<(), SqlError> {
        let grown = self.counted(tallies, at)?;
        let dialect = self.context.dialect;
        self.kept.borrow_mut().grew(grown, part(dialect), dialect)
    }

    /// Adds the row at `at` to `tallies`, and gives how many bytes more they keep.
    fn counted(&self, tallies: &mut [Tally], at: usize) -> Result<usize, SqlError> {
        self.added.set(self.added.get() + 1);
        if self.added.get().is_multiple_of(PACE) {
            memory::check(self.context.dialect)?;
        }
        let read = reader(&self.rows[at]);
        let mut grown = 0;
        for (tally, call) in tallies.iter_mut().zip(&self.grouping.calls) {
            grown += tally.add(call, self.context, &read)?;
        }
        Ok(grown)
    }

    /// The tallies of the rows at `places`, which are kept only until they are shown.
    fn sum(&self, places: &[usize]) -> Result<Vec<Tally>, SqlError> {
        let mut tallies = self.none();
        for at in places {
            self.counted(&mut tallies, *at)?;
        }
        Ok(tallies)
    }

    fn shown(&self, keys: &[Value], tallies: &[Tally]) -> Result<Vec<Value>, SqlError> {
        let calls = tallies.iter().zip(&self.grouping.calls);
        let values: Vec<Value> = calls.map(|(tally, call)| tally.value(call)).collect();
        let read = |name: &str| of_group(keys, &values, name);
        let shown = self.grouping.shown.iter().take(self.count);
        shown
            .map(|shown| shown.evaluate(self.context, &read))
            .collect()
    }
}

/// Reads the fields of `row`.
fn reader(row: &Row) -> impl Fn(&str) -> Value {
    |name| row.get(name).cloned().unwrap_or_default()
}
