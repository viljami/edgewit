//! Which buckets of a histogram a document is in: those of its values, and every one that its ranges reach (ADR 0225).

use std::ops::ControlFlow;

use num_traits::AsPrimitive;

use super::super::{
    calendar::Rounding,
    keyed::BUCKET,
    plan::Plan,
    request::{Agg, AggKind},
    state::bucket_key,
    values::{Key, Val, to_f64, to_i64},
};
use crate::{
    breaker,
    mapping::FieldType,
    ranges::{self, End},
    stop::Pace,
};

/// Gives `add` the key of each bucket of `agg` that a document with `values` is in, once and in order, until it breaks.
pub fn each(agg: &Agg, plan: &Plan, values: &[Val], mut add: impl FnMut(Key) -> ControlFlow<()>) {
    if let Some(ends) = &plan.ends {
        reached(agg, plan, ends, values, add);
        return;
    }
    let keys = values
        .iter()
        .filter_map(|value| bucket_key(agg, plan.hard, value));
    let mut keys: Vec<Key> = keys.collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        if add(key).is_break() {
            return;
        }
    }
}

/// The same for a document whose `values` are ranges with ends of the type `ends`: the texts of a column, or the two ends
/// of each range as numbers.
fn reached(
    agg: &Agg,
    plan: &Plan,
    ends: &FieldType,
    values: &[Val],
    mut add: impl FnMut(Key) -> ControlFlow<()>,
) {
    let texts = values.iter().filter_map(|value| match value {
        Val::Text(text) => Some(text),
        _ => None,
    });
    let pairs = values
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|[low, high]| Some([end(low)?, end(high)?]));
    let ranges = texts
        .flat_map(|text| ranges::split(text, ends))
        .chain(pairs);
    // In the order of their starts, so a bucket that is behind the last one was reached before.
    if let Some(rounding) = agg.kind.rounding() {
        let mut last = None;
        for range in ranges {
            let [low, high] = plan.hard.narrowed(range.map(millis), to_i64);
            if dates(rounding, [low, high], &mut last, &mut add).is_break() {
                return;
            }
        }
    } else if let AggKind::Histogram {
        interval, offset, ..
    } = agg.kind
    {
        let grid = Grid { interval, offset };
        let mut last = None;
        for range in ranges {
            let [low, high] = plan.hard.narrowed(range.map(number), |bound| bound);
            if numbers(grid, [low, high], &mut last, &mut add).is_break() {
                return;
            }
        }
    }
}

fn dates(
    rounding: Rounding<'_>,
    [low, high]: [i64; 2],
    last: &mut Option<i64>,
    add: &mut impl FnMut(Key) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let (mut key, end) = (rounding.round(low), rounding.round(high));
    if let Some(last) = *last
        && key <= last
    {
        key = rounding.next(last);
    }
    fits(to_f64(rounding.least_between(key, end)))?;
    let mut pace = Pace::default();
    while key <= end && !pace.late() {
        add(Key::Long(key))?;
        *last = Some(key);
        let next = rounding.next(key);
        if next <= key {
            return ControlFlow::Break(());
        }
        key = next;
    }
    ControlFlow::Continue(())
}

/// The buckets of a `histogram`, by their numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub interval: f64,
    pub offset: f64,
}

impl Grid {
    /// The number of the bucket that `x` is in.
    #[must_use]
    pub fn index(self, x: f64) -> f64 {
        ((x - self.offset) / self.interval).floor()
    }

    /// The key of the bucket with the number `index`.
    #[must_use]
    pub fn key(self, index: f64) -> f64 {
        index * self.interval + self.offset
    }

    /// The key of the bucket that `x` is in.
    #[must_use]
    pub fn round(self, x: f64) -> f64 {
        self.key(self.index(x))
    }
}

fn numbers(
    grid: Grid,
    [low, high]: [f64; 2],
    last: &mut Option<f64>,
    add: &mut impl FnMut(Key) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let (mut index, end) = (grid.index(low), grid.index(high));
    if let Some(last) = *last
        && index <= last
    {
        index = last + 1.0;
    }
    fits(end - index)?;
    let mut pace = Pace::default();
    while index <= end && !pace.late() {
        add(Key::Double(grid.key(index)))?;
        *last = Some(index);
        let next = index + 1.0;
        if next <= index {
            return ControlFlow::Break(());
        }
        index = next;
    }
    ControlFlow::Continue(())
}

/// Breaks once the search is past the memory limit.
pub fn goes_on() -> ControlFlow<()> {
    if breaker::tripped() {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

/// Breaks, and lets the search fail, when `count` buckets are more than the node may keep: OpenSearch makes them until
/// they are.
fn fits(count: f64) -> ControlFlow<()> {
    let count: usize = if count.is_nan() {
        usize::MAX
    } else {
        count.as_()
    };
    if breaker::refuses(count.saturating_mul(BUCKET)) {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

/// The end that the number `value` is.
fn end(value: &Val) -> Option<End> {
    match value {
        Val::Int(end) => Some(End::Whole(*end)),
        Val::Float(end) => Some(End::Fraction(*end)),
        _ => None,
    }
}

/// An end of a range of dates.
fn millis(end: End) -> i64 {
    match end {
        End::Whole(millis) => millis,
        End::Fraction(_) | End::Address(_) => 0,
    }
}

/// An end of a range of numbers.
fn number(end: End) -> f64 {
    match end {
        End::Whole(number) => to_f64(number),
        End::Fraction(number) => number,
        End::Address(_) => f64::NAN,
    }
}

#[cfg(test)]
mod tests;
