//! From the buckets that all shards found to those that show, as OpenSearch reduces them.

use super::{AutoDates, Found, start, to_i64};
use crate::{
    aggs::{max_buckets, request::Agg, state::Bucket},
    error::IndexError,
};

/// The buckets to show, by their start, and the length of each, such as `30m`.
pub type Shown = (Vec<(i64, Bucket)>, String);

/// What `found` shows.
///
/// # Errors
///
/// `too_many_buckets_exception` when the times are so far apart that a bucket for each year would be too many.
pub fn shown(agg: &Agg, asked: &AutoDates, found: Found) -> Result<Shown, IndexError> {
    let mut at = found.at;
    let rows = found.buckets.into_sorted().into_iter();
    let rows = rows.map(|(key, bucket)| (start(&key), bucket)).collect();
    let mut rows = fewer(agg, asked, rows, &mut at);
    if let (Some((first, _)), Some((last, _))) = (rows.first(), rows.last()) {
        let least = unit_for(asked, *first, *last, at);
        rows = longer(agg, asked, rows, least);
        at = least;
        rows = filled(agg, asked, rows, at)?;
    }
    rows = fewer(agg, asked, rows, &mut at);
    let length = AutoDates::length(at);
    let mut span = 1;
    if rows.len() > asked.buckets {
        let spans = length.spans.iter().copied();
        let enough = spans
            .into_iter()
            .find(|span| rows.len().div_ceil(*span) <= asked.buckets);
        if let Some(enough) = enough {
            span = enough;
            rows = joined(agg, rows, span);
        }
    }
    Ok((rows, format!("{span}{}", length.letter)))
}

/// `rows` in longer units, from the one at place `at` on, until they are few enough.
fn fewer(
    agg: &Agg,
    asked: &AutoDates,
    mut rows: Vec<(i64, Bucket)>,
    at: &mut usize,
) -> Vec<(i64, Bucket)> {
    while AutoDates::length(*at).exceeds(rows.len(), asked.buckets) && !AutoDates::is_longest(*at) {
        *at += 1;
        rows = longer(agg, asked, rows, *at);
    }
    rows
}

/// `rows` in the unit at place `at`.
fn longer(agg: &Agg, asked: &AutoDates, rows: Vec<(i64, Bucket)>, at: usize) -> Vec<(i64, Bucket)> {
    let mut merged: Vec<(i64, Bucket)> = Vec::new();
    for (key, bucket) in rows {
        let key = asked.round(at, key);
        match merged.last_mut() {
            Some((last, same)) if *last == key => same.merge(bucket, agg),
            _ => merged.push((key, bucket)),
        }
    }
    merged
}

/// The first unit, from the one at place `at` on, whose buckets from `first` to `last` are few enough.
fn unit_for(asked: &AutoDates, first: i64, last: i64, at: usize) -> usize {
    let mut unit = at;
    // Counting the buckets takes long when they are short, so it starts at the unit before the first that may do.
    for later in at + 1..super::LENGTHS.len() {
        let length = AutoDates::length(later);
        if last.saturating_sub(first) / length.millis < to_i64(asked.buckets * length.longest()) {
            unit = later - 1;
            break;
        }
    }
    while !AutoDates::is_longest(unit) {
        let most = asked.buckets * AutoDates::length(unit).longest();
        let mut key = first;
        let mut count = 0;
        while key < last && count <= most {
            key = asked.next(unit, key);
            count += 1;
        }
        if count <= most {
            break;
        }
        unit += 1;
    }
    unit
}

/// `rows` and an empty bucket for each unit between them that has none.
fn filled(
    agg: &Agg,
    asked: &AutoDates,
    rows: Vec<(i64, Bucket)>,
    at: usize,
) -> Result<Vec<(i64, Bucket)>, IndexError> {
    let most = max_buckets();
    let mut all: Vec<(i64, Bucket)> = Vec::new();
    for (key, bucket) in rows {
        while let Some((last, _)) = all.last() {
            let next = asked.next(at, *last);
            if next >= key || next <= *last {
                break;
            }
            if all.len() > most {
                return Err(IndexError::too_many_buckets(most, all.len()));
            }
            all.push((next, Bucket::new(&agg.subs, false)));
        }
        all.push((key, bucket));
    }
    Ok(all)
}

/// Each `span` of `rows` as one bucket.
fn joined(agg: &Agg, rows: Vec<(i64, Bucket)>, span: usize) -> Vec<(i64, Bucket)> {
    let mut merged: Vec<(i64, Bucket)> = Vec::new();
    for (place, (key, bucket)) in rows.into_iter().enumerate() {
        match merged.last_mut() {
            Some((_, same)) if place % span != 0 => same.merge(bucket, agg),
            _ => merged.push((key, bucket)),
        }
    }
    merged
}
