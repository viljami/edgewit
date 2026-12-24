//! Going through the hits of a search page by page (ADR 0238), for a statement whose condition or order takes more than
//! the index has: each hit is computed, and the rows the statement answers are kept.

use std::cmp::Ordering;

use serde_json::{Value, json};

use super::{
    SqlError,
    dsl::{Key, MAX_ROWS, Search},
    expression::Context,
    grouped::compare_values,
    parser::Select,
    rows::Computed,
};

/// How many hits are read at a time.
pub const PAGE: u64 = 1_000;

/// The hits kept so far.
#[derive(Debug)]
pub struct Scan {
    rest: Vec<Computed>,
    order: Vec<Key>,
    offset: usize,
    /// How many rows are wanted, those skipped by `OFFSET` too.
    wanted: usize,
    /// Each hit's source, and the values it is sorted by.
    kept: Vec<(Vec<Value>, Value)>,
}

impl Scan {
    /// The scan of `search`, made for `select`, and the body of its pages.
    #[must_use]
    pub fn new(search: Search, select: &Select) -> (Self, Value) {
        let mut body = search.body;
        body["size"] = PAGE.into();
        body["track_total_hits"] = true.into();
        if body.get("sort").is_none() {
            // No score is asked for.
            body["sort"] = json!(["_doc"]);
        }
        let room = MAX_ROWS.saturating_sub(select.offset);
        let limit = select.limit.map_or(room, |limit| limit.min(room));
        let count = |rows: u64| usize::try_from(rows).unwrap_or(usize::MAX);
        let scan = Self {
            rest: search.rest,
            order: search.order,
            offset: count(select.offset),
            wanted: count(select.offset.saturating_add(limit)),
            kept: Vec::new(),
        };
        (scan, body)
    }

    /// Adds the hits with `sources`, those that meet the condition.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed.
    pub fn add(&mut self, sources: Vec<Value>, context: &Context) -> Result<(), SqlError> {
        for source in sources {
            if self.is_done() {
                break;
            }
            let mut is_met = true;
            for condition in &self.rest {
                is_met = is_met && condition.is_met(&source, context)?;
            }
            if is_met {
                let keys = self
                    .order
                    .iter()
                    .map(|key| key.value.value(&source, context));
                self.kept.push((keys.collect::<Result<_, _>>()?, source));
            }
        }
        // Rows that cannot be among the first any more go, so that a scan of a large index stays small.
        if self.kept.len() > self.wanted.saturating_mul(2) {
            self.sort();
            self.kept.truncate(self.wanted);
        }
        Ok(())
    }

    /// Whether no other hit can change the rows: as many as asked for, in the order the search gives them.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.wanted <= self.offset || self.order.is_empty() && self.kept.len() >= self.wanted
    }

    /// The sources of the rows, in order.
    #[must_use]
    pub fn finish(mut self) -> Vec<Value> {
        self.sort();
        let rows = self.kept.into_iter().take(self.wanted).skip(self.offset);
        rows.map(|(_, source)| source).collect()
    }

    /// Sorts the hits by their keys; hits with equal ones stay in the order they came in.
    fn sort(&mut self) {
        let order = &self.order;
        self.kept.sort_by(|(left, _), (right, _)| {
            order
                .iter()
                .zip(left.iter().zip(right))
                .map(|(key, pair)| compare_values(pair, key.ascending, key.nulls_first))
                .find(|ordering| ordering.is_ne())
                .unwrap_or(Ordering::Equal)
        });
    }
}

#[cfg(test)]
mod tests;
