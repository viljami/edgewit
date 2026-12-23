//! What the texts of a segment's column are to an aggregation, known by their ordinals: the addresses of an `ip_range`
//! and the points of a `geo_point` field. A document then needs no text to be read and parsed.

use tantivy::{
    DocId,
    columnar::{StrColumn, TermOrdHit},
};

use crate::{
    aggs::{
        ip_range::IpRanges,
        request::{Agg, AggKind},
        values::{Typed, Val},
    },
    breaker,
    geo::Point,
    stop::Pace,
};

/// The points of a segment are all read once one in so many of them has been asked for. Reading one alone takes about as
/// long as reading 50 in a row.
const PART: usize = 64;

#[derive(Debug, Default)]
pub enum Known {
    /// Each text is read when a document has it.
    #[default]
    Nothing,
    /// The ordinals in each range of addresses, from the first on and before the second.
    Ranges(Vec<(u64, u64)>),
    /// Points that documents had so far, each read alone.
    Counted(usize),
    /// Every point, by its ordinal, in the steps of [`Point::steps`].
    Points(Vec<(i32, i32)>),
}

impl Known {
    /// What `agg` can know of `column`, the texts of a field of type `typed`.
    pub(super) fn of(agg: &Agg, typed: &Typed, column: Option<&StrColumn>) -> Self {
        let Some(column) = column else {
            return Self::Nothing;
        };
        match (&agg.kind, typed) {
            (AggKind::IpRange(ranges), _) => {
                ordinals(ranges, column).map_or(Self::Nothing, Self::Ranges)
            }
            (_, Typed::GeoPoint) => Self::Counted(0),
            _ => Self::Nothing,
        }
    }

    /// Replaces `values` with those of `doc`: ordinals for ranges, points for points. False when the texts must be
    /// read instead.
    pub(super) fn read(
        &mut self,
        column: Option<&StrColumn>,
        doc: DocId,
        values: &mut Vec<Val>,
    ) -> bool {
        let Some(column) = column else {
            return false;
        };
        if let Self::Counted(count) = self {
            *count += 1;
            if *count <= column.num_terms() / PART {
                return false;
            }
            *self = points(column).map_or(Self::Nothing, Self::Points);
        }
        values.clear();
        match self {
            Self::Nothing | Self::Counted(_) => return false,
            Self::Ranges(_) => {
                let ordinals = column
                    .term_ords(doc)
                    .filter_map(|ord| i64::try_from(ord).ok());
                values.extend(ordinals.map(Val::Int));
            }
            Self::Points(points) => {
                let at = |ord| points.get(usize::try_from(ord).ok()?);
                let steps = column.term_ords(doc).filter_map(at);
                values.extend(steps.map(|steps| Val::Point(Point::at(*steps))));
                if values.len() > 1 {
                    values.sort_by_key(|value| match value {
                        Val::Point(point) => point.steps(),
                        _ => (0, 0),
                    });
                }
            }
        }
        true
    }

    /// Whether one of `values`, as [`Known::read`] or the plan gave them, is in the range at `place` of `ranges`.
    pub fn takes(&self, ranges: &IpRanges, place: usize, values: &[Val]) -> bool {
        let Self::Ranges(known) = self else {
            return ranges.takes(place, values);
        };
        let Some(&(from, to)) = known.get(place) else {
            return false;
        };
        let is_in = |ord: i64| u64::try_from(ord).is_ok_and(|ord| from <= ord && ord < to);
        values.iter().any(|value| match value {
            Val::Int(ord) => is_in(*ord),
            // The `missing` value has no ordinal.
            other => ranges.takes(place, std::slice::from_ref(other)),
        })
    }
}

/// The ordinals of `column` in each of `ranges`, or none when the column cannot be read.
fn ordinals(ranges: &IpRanges, column: &StrColumn) -> Option<Vec<(u64, u64)>> {
    let count = u64::try_from(column.num_terms()).ok()?;
    let first = |bound: &String| match column.dictionary().term_ord_or_next(bound) {
        // Past the last text, the next is none of the column's.
        Ok(TermOrdHit::Exact(ord) | TermOrdHit::Next(ord)) => Some(ord.min(count)),
        Err(_) => None,
    };
    let bounds = ranges.ranges.iter().map(|range| {
        let from = range.from.as_ref().map_or(Some(0), first)?;
        Some((from, range.to.as_ref().map_or(Some(count), first)?))
    });
    bounds.collect()
}

/// Every point of `column`, or none when the search has no time left or the column cannot be read.
fn points(column: &StrColumn) -> Option<Vec<(i32, i32)>> {
    breaker::grew(column.num_terms() * size_of::<(i32, i32)>());
    let mut points = Vec::with_capacity(column.num_terms());
    let mut stream = column.dictionary().stream().ok()?;
    let mut pace = Pace::default();
    while stream.advance() {
        if pace.late() {
            return None;
        }
        let text = std::str::from_utf8(stream.key()).ok()?;
        points.push(Point::from_indexed(text)?.steps());
    }
    Some(points)
}
