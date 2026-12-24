//! `histogram` and `date_histogram`: buckets of the same length, side by side (ADR 0225).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/histogram/>

use serde_json::Value;

use super::{
    body::{
        calendar, fixed, flag, invalid, invalid_in, mistyped, number, refused, text, unknown, whole,
    },
    order,
    request::{AggKind, Interval, Order},
    values::to_i64,
    zone::Zone,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    units,
};

/// What both take: which of the buckets show, and how.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Frame {
    pub min_doc_count: u64,
    pub keyed: bool,
    /// Empty for the order of the keys.
    pub order: Vec<Order>,
    /// The buckets that show even when they are empty.
    pub extended: Option<Bounds>,
    /// The only buckets there are.
    pub hard: Option<Bounds>,
}

/// `extended_bounds` or `hard_bounds` as the request gives them: `null` for one left out. Those of a `histogram` are
/// numbers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bounds {
    pub min: Value,
    pub max: Value,
}

impl Frame {
    /// Takes `field` of an aggregation of the type `agg`, when it is one of these.
    fn take(&mut self, agg: &str, field: &Field) -> Result<(), IndexError> {
        match field.name.as_str() {
            "min_doc_count" => self.min_doc_count = whole(agg, field, 0)?,
            "keyed" => self.keyed = flag(agg, field)?,
            "order" => self.order = order::parse(agg, field)?,
            "extended_bounds" => self.extended = Some(bounds(agg, field)?),
            "hard_bounds" => self.hard = Some(bounds(agg, field)?),
            _ => return Err(unknown(agg, field)),
        }
        Ok(())
    }
}

/// The parameters of a `histogram`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception`.
pub(super) fn parse(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let agg = "histogram";
    let (mut interval, mut offset) = (0.0, 0.0);
    let mut frame = Box::<Frame>::default();
    for field in fields {
        match field.name.as_str() {
            "interval" => {
                interval = number(agg, field)?;
                if interval <= 0.0 {
                    return Err(invalid(agg, field));
                }
            }
            "offset" => offset = number(agg, field)?,
            _ => frame.take(agg, field)?,
        }
    }
    Ok(AggKind::Histogram {
        interval,
        offset,
        frame,
    })
}

/// The parameters of a `date_histogram`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception`.
pub(super) fn parse_dates(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let agg = "date_histogram";
    let (mut interval, mut offset, mut zone) = (None, 0, Zone::UTC);
    let mut frame = Box::<Frame>::default();
    for field in fields {
        match field.name.as_str() {
            "calendar_interval" => {
                let unit = calendar(&text(agg, field)?).ok_or_else(|| invalid(agg, field))?;
                interval = Some(Interval::Calendar(unit));
            }
            "fixed_interval" => {
                let span = fixed(&text(agg, field)?).ok_or_else(|| invalid(agg, field))?;
                interval = Some(Interval::Fixed(span));
            }
            // Deprecated in OpenSearch but still accepted, and what Grafana sends: a calendar unit is a calendar
            // interval, any other span a fixed one, and a number milliseconds.
            "interval" => interval = Some(legacy_interval(agg, field)?),
            "offset" => offset = shift(agg, field)?,
            "time_zone" => zone = Zone::of_agg(agg, field)?,
            _ => frame.take(agg, field)?,
        }
    }
    Ok(AggKind::DateHistogram {
        interval,
        offset,
        zone,
        frame,
    })
}

fn legacy_interval(agg: &str, field: &Field) -> Result<Interval, IndexError> {
    if let Some(millis) = field.value.to_value().as_i64() {
        let fixed = (millis > 0).then_some(Interval::Fixed(millis));
        return fixed.ok_or_else(|| invalid(agg, field));
    }
    let span = text(agg, field)?;
    calendar(&span)
        .map(Interval::Calendar)
        .or_else(|| fixed(&span).map(Interval::Fixed))
        .ok_or_else(|| invalid(agg, field))
}

/// The `offset` of a `date_histogram` in milliseconds: a number, or a time such as `+6h` or `-1d`.
fn shift(agg: &str, field: &Field) -> Result<i64, IndexError> {
    let text = match &field.value.kind {
        Kind::Number(_) => {
            let millis = field.value.to_value();
            let cut = || millis.as_f64().map(|millis| to_i64(millis.trunc()));
            let millis = millis.as_i64().or_else(cut);
            return millis.ok_or_else(|| invalid(agg, field));
        }
        Kind::String(text) => text,
        _ => return Err(mistyped(agg, field)),
    };
    let refused = |cause| refused(agg, field, field.value.pos, cause);
    if text.is_empty() {
        let why = "Index 0 out of bounds for length 0";
        return Err(refused(IndexError::illegal_argument(why)));
    }
    let (time, sign) = match text.strip_prefix('-') {
        Some(time) => (time, -1),
        None => (text.strip_prefix('+').unwrap_or(text), 1),
    };
    let time = units::time_value("DateHistogramAggregationBuilder.parseOffset", time);
    // OpenSearch reads `-1` as one millisecond less than nothing.
    let millis = time
        .map_err(refused)?
        .map_or(Ok(-1), |time| i64::try_from(time.as_millis()));
    Ok(sign * millis.unwrap_or(i64::MAX))
}

/// The bounds that `field` gives.
fn bounds(agg: &str, field: &Field) -> Result<Bounds, IndexError> {
    let is_dates = agg == "date_histogram";
    let inner = if is_dates { "bounds" } else { "double_bounds" };
    let Kind::Object(given) = &field.value.kind else {
        return Err(mistyped(agg, field));
    };
    let (mut bounds, mut is_finite) = (Bounds::default(), true);
    for part in given {
        let side = match part.name.as_str() {
            "min" => &mut bounds.min,
            "max" => &mut bounds.max,
            _ => {
                return Err(invalid_in(agg, field, part, unknown(inner, part)));
            }
        };
        let value = part.value.to_value();
        *side = match &part.value.kind {
            Kind::Null => Value::Null,
            Kind::Number(_) | Kind::String(_) if is_dates => {
                let is_whole = || value.as_f64().is_some_and(|number| number.fract() == 0.0);
                let time = (value.is_string() || is_whole()).then_some(value);
                time.ok_or_else(|| invalid_in(agg, field, part, invalid(inner, part)))?
            }
            Kind::Number(_) | Kind::String(_) => {
                let bound = number(inner, part);
                let bound = bound.map_err(|why| invalid_in(agg, field, part, why))?;
                let shown = serde_json::Number::from_f64(bound).map(Value::Number);
                is_finite &= shown.is_some();
                shown.unwrap_or_default()
            }
            _ => return Err(invalid_in(agg, field, part, mistyped(inner, part))),
        };
    }
    // OpenSearch checks two numbers once it has read the second.
    let is_around = |min: f64| bounds.max.as_f64().is_none_or(|max| max >= min);
    if is_dates || is_finite && bounds.min.as_f64().is_none_or(is_around) {
        return Ok(bounds);
    }
    let why = format!("Failed to build [{inner}] after last required field arrived");
    let unbuilt = IndexError::of(ErrorKind::XContentParseException, why);
    Err(match given.as_slice() {
        [_, last] => {
            let cause = refused(inner, last, last.value.pos, unbuilt);
            invalid_in(agg, field, last, cause)
        }
        _ => refused(agg, field, field.value.end, unbuilt),
    })
}

pub(super) mod keys;
pub(super) mod limits;

#[cfg(test)]
mod tests;
