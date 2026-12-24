//! `range` and `term` on a field of ranges (ADR 0224).
//! <https://docs.opensearch.org/3.10/query-dsl/term/range/>

use std::ops::Bound;

use serde_json::Value;
use tantivy::query::EmptyQuery;

use super::{Compiled, Context, constant, dated, range::bounds, shard_error, text};
use crate::{
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    mapping::{FieldType, exact},
    ranges::{End, address, past_the_last},
    search::{query::Range, ranges::RangesQuery},
};

/// The first and the last value of `range` for a field whose ranges have ends of the type `of`, with `now` in epoch
/// milliseconds. The first is above the last when there is nothing between its bounds.
///
/// # Errors
///
/// OpenSearch's for a bound that `of` does not read, and for bounds the wrong way round.
pub fn ends(now: i64, of: &FieldType, range: &Range) -> Result<[End; 2], IndexError> {
    let (lower, upper) = bounds(range, |value, round_up| {
        end(now, of, range, (value, round_up))
    })?;
    let [least, most] = End::outermost(of);
    let given = |bound: &Bound<End>, open: End| match bound {
        Bound::Included(end) | Bound::Excluded(end) => *end,
        Bound::Unbounded => open,
    };
    let (low, high) = (given(&lower, least), given(&upper, most));
    if low.code() > high.code() {
        return Err(IndexError::illegal_argument(format!(
            "Range query `from` value ({}) is greater than `to` value ({})",
            low.shown(of),
            high.shown(of)
        )));
    }
    let inner = |bound: Bound<End>, end: End, above: bool| match bound {
        Bound::Excluded(_) => end.next(of, above).ok_or_else(|| past_the_last(above)),
        _ => Ok(end),
    };
    Ok([inner(lower, low, true)?, inner(upper, high, false)?])
}

/// One bound of `range`.
fn end(
    now: i64,
    of: &FieldType,
    range: &Range,
    (value, round_up): (&Value, bool),
) -> Result<End, IndexError> {
    let read = match of {
        FieldType::Date(_) => {
            let format = range.format.as_deref();
            let format = format.unwrap_or_else(|| fields::date_format(of));
            return dated(now, of, format, value, (round_up, &range.zone)).map(End::Whole);
        }
        FieldType::Ip => Some(Indexed::Keyword(address(&text(value))?)),
        _ => fields::coerce(of, &exact(of, value)?),
    };
    read.as_ref()
        .and_then(End::of)
        .ok_or_else(|| IndexError::number_format(&text(value)))
}

/// The `range` that a `term` query for `value` is on a field of ranges: a day stands for all of it.
#[must_use]
pub fn around(path: &str, value: &Value, boost: f32) -> Range {
    Range {
        field: path.to_owned(),
        gte: Some(value.clone()),
        lte: Some(value.clone()),
        boost,
        ..Range::default()
    }
}

/// The documents with a range that lies to `range` as its `relation` says; without bounds, those with any.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for bounds that the field does not read.
pub fn between(ctx: &Context<'_>, of: &FieldType, range: &Range) -> Result<Compiled, IndexError> {
    let [low, high] = ends(ctx.now, of, range).map_err(|why| {
        if why.kind == ErrorKind::ParseException {
            return why;
        }
        shard_error(ctx, format!("failed to create query: {}", why.reason)).with_caused_by(why)
    })?;
    let (low, high) = (low.code(), high.code());
    if low > high {
        return Ok(Box::new(EmptyQuery));
    }
    let query = RangesQuery::new(&range.field, [low, high], range.relation);
    Ok(constant(Box::new(query), range.boost))
}
