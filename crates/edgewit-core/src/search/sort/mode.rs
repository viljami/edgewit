//! What a document with several values sorts by (`mode`).
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/search/MultiValueMode.java>

use std::cmp::Ordering;

use num_traits::AsPrimitive;

use crate::search::request::SortMode;

/// The whole number `mode` makes of `values`; `None` without values. A sum past the end of a long wraps, and an
/// average or a median between two values rounds half up, as Java does.
pub(super) fn whole(values: impl Iterator<Item = i64>, mode: SortMode) -> Option<i64> {
    match mode {
        SortMode::Min => values.min(),
        SortMode::Max => values.max(),
        SortMode::Sum | SortMode::Avg => {
            let (total, count) = total(values, i64::wrapping_add)?;
            Some(if mode == SortMode::Sum || count == 1 {
                total
            } else {
                round(wide(total) / size(count))
            })
        }
        SortMode::Median => middle(values, i64::cmp).map(|(low, high)| match high {
            None => low,
            Some(high) => round(f64::midpoint(wide(low), wide(high))),
        }),
    }
}

/// The `unsigned_long` `mode` makes of `values`; `None` without values. A sum past the end wraps, also the one that an
/// average or a median is made of, and a half rounds up, as in OpenSearch.
pub(super) fn unsigned(values: impl Iterator<Item = u64>, mode: SortMode) -> Option<u64> {
    match mode {
        SortMode::Min => values.min(),
        SortMode::Max => values.max(),
        SortMode::Sum => total(values, u64::wrapping_add).map(|(total, _)| total),
        SortMode::Avg => total(values, u64::wrapping_add).map(|(total, count)| {
            let count: u64 = count.as_();
            total / count + u64::from(total % count * 2 >= count)
        }),
        SortMode::Median => middle(values, u64::cmp).map(|(low, high)| match high {
            None => low,
            Some(high) => low.wrapping_add(high).div_ceil(2),
        }),
    }
}

/// The decimal number `mode` makes of `values`; `None` without values.
pub(super) fn decimal(values: impl Iterator<Item = f64>, mode: SortMode) -> Option<f64> {
    match mode {
        SortMode::Min => values.min_by(f64::total_cmp),
        SortMode::Max => values.max_by(f64::total_cmp),
        SortMode::Sum => total(values, |a, b| a + b).map(|(total, _)| total),
        SortMode::Avg => total(values, |a, b| a + b).map(|(total, count)| total / size(count)),
        SortMode::Median => middle(values, f64::total_cmp)
            .map(|(low, high)| high.map_or(low, |high| f64::midpoint(low, high))),
    }
}

/// The sum of `values`, and how many there are.
fn total<T>(values: impl Iterator<Item = T>, add: impl Fn(T, T) -> T) -> Option<(T, usize)> {
    values
        .map(|value| (value, 1))
        .reduce(|(total, count), (value, one)| (add(total, value), count + one))
}

/// The value in the middle, and the one after it when an even number of values has two there.
fn middle<T: Copy>(
    values: impl Iterator<Item = T>,
    compare: impl Fn(&T, &T) -> Ordering,
) -> Option<(T, Option<T>)> {
    let mut values: Vec<T> = values.collect();
    values.sort_unstable_by(compare);
    let half = values.len() / 2;
    if values.len() % 2 == 1 {
        return Some((values[half], None));
    }
    Some((*values.get(half.checked_sub(1)?)?, Some(values[half])))
}

fn size(count: usize) -> f64 {
    count.as_()
}

fn wide(value: i64) -> f64 {
    value.as_()
}

/// Java's `Math.round`: to the nearest whole number, and up from halfway.
fn round(value: f64) -> i64 {
    let floor = value.floor();
    let up = value - floor >= 0.5;
    let floor: i64 = floor.as_();
    floor.saturating_add(up.into())
}

#[cfg(test)]
mod tests;
