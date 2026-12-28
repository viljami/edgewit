//! Matching the rows of tables, one table after another. The rows of each table are kept once, and a row of the join is a
//! list of their places.

use std::collections::HashMap;

use serde_json::Value;

use super::{Join, Place};
use crate::{
    breaker,
    sql::{
        SqlError,
        expression::Key,
        memory::{self, Kept},
    },
};

/// The place of a row that is not there: its table had no match.
const NONE: u32 = u32::MAX;

/// What the statement is called in the error of too much memory.
pub(super) const WHAT: &str = "JOIN";

/// How many pairs are matched between two looks at whether somebody still waits.
const PACE: usize = 4096;

/// The rows matched so far.
#[derive(Debug, Default)]
pub struct Rows {
    /// The rows of each table.
    tables: Vec<Vec<Vec<Value>>>,
    /// The places of the rows that belong together, one for each table, one row after another.
    places: Vec<u32>,
    pub(super) kept: Kept,
}

impl Rows {
    /// The rows matched so far, each as its places.
    pub(super) fn tuples(&self) -> impl Iterator<Item = &[u32]> {
        self.places.chunks_exact(self.tables.len().max(1))
    }

    /// The value of the field `name` in the row at `tuple`; `NULL` where its table had no match.
    pub(super) fn value(
        &self,
        places: &HashMap<String, Place>,
        tuple: &[u32],
        name: &str,
    ) -> Value {
        let found = places.get(name).and_then(|place| {
            let row = usize::try_from(*tuple.get(place.table)?).ok()?;
            self.tables[place.table].get(row)?.get(place.column)
        });
        found.cloned().unwrap_or_default()
    }

    /// The rows with one more table: `values`, and the rows at `places`, each with the place of its values.
    pub(super) fn with<'a>(
        &mut self,
        values: Vec<Vec<Value>>,
        places: impl Iterator<Item = (usize, &'a Vec<u32>)>,
    ) {
        self.places.clear();
        for (at, tuple) in places {
            self.places.extend(tuple);
            self.places.push(u32::try_from(at).unwrap_or(NONE));
        }
        self.tables.push(values);
    }

    fn push(&mut self, join: &Join, tuple: &[u32]) -> Result<(), SqlError> {
        self.places.extend(tuple);
        self.kept
            .grew(size_of_val(tuple), WHAT, join.context.dialect)
    }
}

impl Join {
    /// Counts `found`, more rows of a table, as kept in `rows`.
    ///
    /// # Errors
    ///
    /// More rows than the node has memory for.
    pub fn keep(&self, rows: &mut Rows, found: &[Vec<Value>]) -> Result<(), SqlError> {
        let row = size_of::<Vec<Value>>();
        let size = |values: &Vec<Value>| row + values.iter().map(breaker::size_of).sum::<usize>();
        let bytes = found.iter().map(size).sum();
        rows.kept.grew(bytes, WHAT, self.context.dialect)
    }

    /// Matches `rows` with the rows `next` of the table after them.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, and more rows than the node has memory for.
    pub fn matched(&self, mut rows: Rows, next: Vec<Vec<Value>>) -> Result<Rows, SqlError> {
        let at = rows.tables.len();
        let count = u32::try_from(next.len())
            .ok()
            .filter(|count| *count < NONE)
            .ok_or_else(|| SqlError::unsupported("A table of more than 4,294,967,294 rows"))?;
        let before = std::mem::take(&mut rows.places);
        rows.tables.push(next);
        if at == 0 {
            for row in 0..count {
                rows.push(self, &[row])?;
            }
            return Ok(rows);
        }
        let read = &self.tables[at];
        let found = self.found(&mut rows, (at, count))?;
        let every: Vec<u32> = if read.keys.is_empty() {
            (0..count).collect()
        } else {
            Vec::new()
        };
        let mut has_match = vec![
            false;
            if read.how.keeps_right() {
                next_len(count)
            } else {
                0
            }
        ];
        let mut pairs = 0;
        let mut tuple = Vec::with_capacity(at + 1);
        for left in before.chunks_exact(at) {
            let candidates = if read.keys.is_empty() {
                Some(&every)
            } else {
                let read = |name: &str| rows.value(&self.places, left, name);
                self.key(at, |(before, _)| before.key(&self.context, &read))?
                    .and_then(|key| found.get(&key))
            };
            let mut is_matched = false;
            for row in candidates.into_iter().flatten() {
                pairs += 1;
                if pairs % PACE == 0 {
                    memory::check(self.context.dialect)?;
                }
                tuple.clear();
                tuple.extend(left);
                tuple.push(*row);
                if !self.is_met(&read.on, &rows, &tuple)? {
                    continue;
                }
                is_matched = true;
                if let Some(matched) = has_match.get_mut(next_len(*row)) {
                    *matched = true;
                }
                rows.push(self, &tuple)?;
            }
            if !is_matched && read.how.keeps_left() {
                tuple.clear();
                tuple.extend(left);
                tuple.push(NONE);
                rows.push(self, &tuple)?;
            }
        }
        for (row, _) in (0..).zip(&has_match).filter(|(_, matched)| !**matched) {
            tuple.clear();
            tuple.resize(at, NONE);
            tuple.push(row);
            rows.push(self, &tuple)?;
        }
        Ok(rows)
    }

    /// The rows of the table `at` its place, `count` of them, by their side of its `=`s.
    fn found(
        &self,
        rows: &mut Rows,
        (at, count): (usize, u32),
    ) -> Result<HashMap<Vec<Key>, Vec<u32>>, SqlError> {
        let mut found: HashMap<Vec<Key>, Vec<u32>> = HashMap::new();
        if self.tables[at].keys.is_empty() {
            return Ok(found);
        }
        let mut tuple = vec![NONE; at + 1];
        for row in 0..count {
            tuple[at] = row;
            let read = |name: &str| rows.value(&self.places, &tuple, name);
            let key = self.key(at, |(_, own)| own.key(&self.context, &read))?;
            let Some(key) = key else {
                continue;
            };
            // Twice, as a map has room for more than it holds.
            let size = 2 * (size_of::<Vec<Key>>() + size_of::<Vec<u32>>())
                + key.iter().map(Key::size).sum::<usize>();
            rows.kept.grew(size, WHAT, self.context.dialect)?;
            found.entry(key).or_default().push(row);
        }
        Ok(found)
    }

    /// The key that `side` gives of each `=` of the table `at` its place; `None` where one is `NULL`.
    fn key(
        &self,
        at: usize,
        side: impl Fn(&(super::Bound, super::Bound)) -> Result<Option<Key>, SqlError>,
    ) -> Result<Option<Vec<Key>>, SqlError> {
        self.tables[at].keys.iter().map(side).collect()
    }

    /// Whether the row at `tuple` meets `conditions`.
    pub(super) fn is_met(
        &self,
        conditions: &[super::Bound],
        rows: &Rows,
        tuple: &[u32],
    ) -> Result<bool, SqlError> {
        let read = |name: &str| rows.value(&self.places, tuple, name);
        for condition in conditions {
            if !condition.is_met(&self.context, &read)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// A place of a row as one of a list, which has no more than a list may hold.
fn next_len(count: u32) -> usize {
    usize::try_from(count).unwrap_or(usize::MAX)
}
