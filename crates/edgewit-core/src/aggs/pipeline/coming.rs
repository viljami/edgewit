//! The buckets that a `moving_avg` foretells: those after the last one with a value, which are there or not.

use serde_json::{Map, Value};

use super::{Pipeline, averages::Averages, buckets::Row, with_meta};
use crate::{
    aggs::{
        histogram::keys::Grid,
        max_buckets,
        plan::Plan,
        render::{java_double, shown_key},
        request::{Agg, AggKind},
        values::{Key, to_f64, to_i64},
    },
    error::IndexError,
};

/// The histogram around a pipeline.
#[derive(Clone, Copy)]
pub(super) struct Parent<'a> {
    pub agg: &'a Agg,
    pub subs: &'a [Agg],
    /// How it shows its keys.
    pub plan: Option<&'a Plan>,
    /// The `interval` that an `auto_date_histogram` chose, such as `7d`.
    pub interval: &'a str,
}

/// Refuses to foretell `predict` buckets after `rows`, if that is more than a search may show.
///
/// # Errors
///
/// `too_many_buckets_exception`.
pub(super) fn check(rows: usize, predict: usize) -> Result<(), IndexError> {
    let (count, limit) = (rows.saturating_add(predict), max_buckets());
    if predict > 0 && count > limit {
        return Err(IndexError::too_many_buckets(limit, count));
    }
    Ok(())
}

/// Adds what `averages` foretell to `rows` as the value of `agg`.
///
/// # Errors
///
/// The interval is lost in the precision of a key.
pub(super) fn add(
    (agg, pipeline): (&Agg, &Pipeline),
    parent: Parent<'_>,
    averages: &Averages,
    rows: &mut Vec<Row>,
) -> Result<(), IndexError> {
    if rows.is_empty() {
        return Ok(());
    }
    // Without any value, OpenSearch goes on from the key 0 at the first bucket.
    let last = averages.last.map(|last| &rows[last].bucket["key"]);
    let mut key = last.and_then(Value::as_f64).unwrap_or(0.0);
    let start = averages.last.unwrap_or(0) + 1;
    for (value, at) in averages.coming.iter().zip(start..) {
        let next = parent.after(key)?;
        key = next
            .number()
            .map_or(f64::NAN, crate::search::column::Num::as_f64);
        if at == rows.len() {
            let bucket = Map::from_iter([("doc_count".to_owned(), 0.into())]);
            rows.push(Row { name: None, bucket });
        }
        let row = &mut rows[at];
        parent.name(&next, row);
        let shown = with_meta(agg, pipeline.single(*value));
        row.bucket.insert(agg.name.clone(), shown);
    }
    Ok(())
}

impl Parent<'_> {
    /// The key of the bucket after the one keyed `key`.
    fn after(&self, key: f64) -> Result<Key, IndexError> {
        let next = match &self.agg.kind {
            AggKind::Histogram {
                interval, offset, ..
            } => {
                let (interval, offset) = (*interval, *offset);
                let next = Grid { interval, offset }.round(key + interval + interval / 2.0);
                if next <= key {
                    let [key, interval] = [key, interval].map(java_double);
                    return Err(IndexError::illegal_argument(format!(
                        "Failed to advance histogram bucket key [{key}] with interval [{interval}]"
                    )));
                }
                return Ok(Key::Double(next));
            }
            AggKind::AutoDates(dates) => {
                // One of the unit, however many of them a bucket has, as in OpenSearch.
                let unit = self
                    .interval
                    .trim_start_matches(|c: char| c.is_ascii_digit());
                dates.end(to_i64(key), &format!("1{unit}"))
            }
            kind => kind.rounding().map(|rounding| rounding.next(to_i64(key))),
        };
        match next.filter(|next| to_f64(*next) > key) {
            Some(next) => Ok(Key::Long(next)),
            None => Err(IndexError::illegal_argument(format!(
                "Failed to advance date histogram bucket key [{}]",
                to_i64(key)
            ))),
        }
    }

    /// Gives `row` the key `key`.
    fn name(&self, key: &Key, row: &mut Row) {
        let Some(plan) = self.plan else {
            return;
        };
        let (shown, text) = shown_key(&self.agg.kind, plan, key);
        let number = shown.as_f64().unwrap_or(f64::NAN);
        row.name = Some(text.clone().unwrap_or_else(|| java_double(number)));
        row.bucket.insert("key".into(), shown);
        if let Some(text) = text {
            row.bucket.insert("key_as_string".into(), text.into());
        }
    }
}
