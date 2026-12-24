//! Which slot of its segment a value of a bucket aggregation maps to.

use num_traits::AsPrimitive;

use crate::{
    aggs::{
        calendar::{DAY, HOUR, MINUTE},
        keyed::MAX_SLOTS,
        request::{Agg, AggKind, Calendar, Interval},
        values::{Typed, to_f64},
        zone::Zone,
    },
    search::column::Columns,
};

/// How a number maps to its bucket's index, before the segment's smallest is taken away.
#[derive(Debug, Clone, Copy)]
pub(super) enum Rule {
    /// `terms`: each value its own bucket.
    Identity,
    /// Buckets `width` wide, starting at `phase`.
    Width { phase: i64, width: i64 },
    /// A `histogram`'s floating-point buckets.
    Histogram { interval: f64, offset: f64 },
}

impl Rule {
    pub(super) fn index(self, x: i64) -> i64 {
        match self {
            Self::Identity => x,
            Self::Width { phase, width } => x.saturating_sub(phase).div_euclid(width),
            Self::Histogram { interval, offset } => ((to_f64(x) - offset) / interval).floor().as_(),
        }
    }

    /// The smallest and largest values with bucket index `index`, when they are cheap to know.
    pub(super) fn span(self, index: i64) -> Option<(i64, i64)> {
        match self {
            Self::Identity => Some((index, index)),
            Self::Width { phase, width } => {
                let low = index.checked_mul(width)?.checked_add(phase)?;
                Some((low, low.checked_add(width - 1)?))
            }
            Self::Histogram { .. } => None,
        }
    }
}

/// How a document's values map to slots in this segment.
#[derive(Debug, Clone, Copy)]
pub(super) enum Slotting {
    None,
    /// A keyword column's ordinals.
    Ordinals {
        count: usize,
    },
    /// A whole-number column's values through `rule`, less `base`.
    Numbers {
        rule: Rule,
        base: i64,
        count: usize,
    },
}

/// The slots of `agg` over `columns`: only for a keyword column alone, whose ordinals are few enough as they are, or a whole-number column alone with a rule
/// that keeps the slots few.
pub(super) fn slotting(agg: &Agg, typed: &Typed, columns: &Columns) -> Slotting {
    let rule = match (&agg.kind, typed) {
        (
            AggKind::Terms { .. }
            | AggKind::RareTerms(_)
            | AggKind::Significant(_)
            | AggKind::Cardinality { .. },
            Typed::Keyword | Typed::Ip,
        ) => {
            return columns.only_text().map_or(Slotting::None, |column| {
                let count = column.num_terms();
                Slotting::Ordinals { count }
            });
        }
        (
            AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_),
            Typed::Integer | Typed::Date(_),
        ) => Rule::Identity,
        (
            AggKind::Histogram {
                interval, offset, ..
            },
            Typed::Integer | Typed::Date(_),
        ) => Rule::Histogram {
            interval: *interval,
            offset: *offset,
        },
        (
            AggKind::DateHistogram {
                interval: Some(interval),
                offset,
                zone: Zone::UTC,
                ..
            },
            Typed::Integer | Typed::Date(_),
        ) => match width(*interval) {
            Some((phase, width)) => Rule::Width {
                phase: phase.saturating_add(*offset),
                width,
            },
            None => return Slotting::None,
        },
        _ => return Slotting::None,
    };
    let Some(column) = columns.only_i64() else {
        return Slotting::None;
    };
    let (low, high) = (
        rule.index(column.min_value()),
        rule.index(column.max_value()),
    );
    high.checked_sub(low)
        .and_then(|span| usize::try_from(span).ok())
        .map(|span| span + 1)
        .filter(|count| *count <= MAX_SLOTS)
        .map_or(Slotting::None, |count| Slotting::Numbers {
            rule,
            base: low,
            count,
        })
}

/// The phase and width of an interval whose buckets all have the same length in UTC.
pub(super) fn width(interval: Interval) -> Option<(i64, i64)> {
    match interval {
        Interval::Fixed(span) if span > 0 => Some((0, span)),
        Interval::Calendar(Calendar::Minute) => Some((0, MINUTE)),
        Interval::Calendar(Calendar::Hour) => Some((0, HOUR)),
        Interval::Calendar(Calendar::Day) => Some((0, DAY)),
        // Weeks start on Monday, and 1970-01-01 was a Thursday.
        Interval::Calendar(Calendar::Week) => Some((-3 * DAY, 7 * DAY)),
        _ => None,
    }
}
