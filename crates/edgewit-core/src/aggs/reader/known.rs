//! What the texts of a segment's column are to an aggregation, known by their ordinals: the addresses of an `ip_range`
//! the points of a `geo_point` field, and the ends of ranges. A document then needs no text to be read and parsed.

use tantivy::{DocId, columnar::StrColumn};

use crate::{
    aggs::{
        ip_range::IpRanges,
        plan::Plan,
        request::{Agg, AggKind},
        values::{Typed, Val},
    },
    breaker,
    geo::Point,
    ranges::End,
    search::column::texts::ord_from,
    stop::Pace,
};

/// The points or ranges of a segment are all read once one in so many of them has been asked for. Reading one alone takes about as
/// long as reading 50 in a row.
const PART: usize = 64;

#[derive(Debug, Default)]
pub enum Known {
    /// Each text is read when a document has it.
    #[default]
    Nothing,
    /// The ordinals in each range of addresses, from the first on and before the second.
    Ranges(Vec<(u64, u64)>),
    /// Documents read so far, each text alone.
    Counted(usize),
    /// Every point, by its ordinal, in the steps of [`Point::steps`].
    Points(Vec<(i32, i32)>),
    /// The ranges of every text, for a histogram of them.
    Spans(Spans),
}

/// The ranges that the texts of a column hold.
#[derive(Debug, Default)]
pub struct Spans {
    /// How many of `codes` are of the texts up to each ordinal, itself included.
    until: Vec<usize>,
    /// The two ends of each range, as their codes.
    codes: Vec<[u64; 2]>,
}

impl Known {
    /// What `agg`, resolved as `plan`, can know of the texts in `column`.
    pub(super) fn of(agg: &Agg, plan: &Plan, column: Option<&StrColumn>) -> Self {
        let Some(column) = column else {
            return Self::Nothing;
        };
        match (&agg.kind, &plan.typed) {
            (AggKind::IpRange(ranges), _) => {
                ordinals(ranges, column).map_or(Self::Nothing, Self::Ranges)
            }
            (_, Typed::GeoPoint) => Self::Counted(0),
            _ if plan.ends.is_some() => Self::Counted(0),
            _ => Self::Nothing,
        }
    }

    /// Replaces `values` with those of `doc`: ordinals for ranges of addresses, points for points, and the
    /// two ends of each range for ranges. False when the texts must be
    /// read instead.
    pub(super) fn read(
        &mut self,
        plan: &Plan,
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
            *self = if plan.ends.is_some() {
                Spans::of(column).map_or(Self::Nothing, Self::Spans)
            } else {
                points(column).map_or(Self::Nothing, Self::Points)
            };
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
            Self::Spans(spans) => {
                let Some(of) = &plan.ends else { return false };
                let ranges = column.term_ords(doc).flat_map(|ord| spans.at(ord));
                values.extend(ranges.flatten().map(|&code| match End::of_bits(code, of) {
                    End::Whole(end) => Val::Int(end),
                    End::Fraction(end) => Val::Float(end),
                    End::Address(_) => Val::Float(f64::NAN),
                }));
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

impl Spans {
    /// Those of every text of `column`, or none when the search has no time left or the column cannot be read.
    fn of(column: &StrColumn) -> Option<Self> {
        breaker::grew(column.num_terms() * size_of::<usize>());
        let mut spans = Self {
            until: Vec::with_capacity(column.num_terms()),
            codes: Vec::with_capacity(column.num_terms()),
        };
        let mut stream = column.dictionary().stream().ok()?;
        let mut pace = Pace::default();
        while stream.advance() {
            if pace.late() || breaker::tripped() {
                return None;
            }
            let (codes, []) = stream.key().as_chunks::<16>() else {
                return None;
            };
            breaker::grew(codes.len() * size_of::<u64>());
            let mut code = codes.iter().map(code);
            while let Some(low) = code.next() {
                spans.codes.push([low?, code.next()??]);
            }
            spans.until.push(spans.codes.len());
        }
        Some(spans)
    }

    /// The ranges of the text with the ordinal `ord`.
    fn at(&self, ord: u64) -> &[[u64; 2]] {
        let found = || {
            let ord = usize::try_from(ord).ok()?;
            let from = ord
                .checked_sub(1)
                .map_or(Some(0), |last| self.until.get(last).copied());
            self.codes.get(from?..*self.until.get(ord)?)
        };
        found().unwrap_or_default()
    }
}

/// The number that 16 hexadecimal `digits` write.
fn code(digits: &[u8; 16]) -> Option<u64> {
    digits.iter().try_fold(0, |code, digit| {
        let digit = char::from(*digit).to_digit(16)?;
        Some(code << 4 | u64::from(digit))
    })
}

/// The ordinals of `column` in each of `ranges`, or none when the column cannot be read.
fn ordinals(ranges: &IpRanges, column: &StrColumn) -> Option<Vec<(u64, u64)>> {
    let count = u64::try_from(column.num_terms()).ok()?;
    let first = |bound: &String| ord_from(column, bound);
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
