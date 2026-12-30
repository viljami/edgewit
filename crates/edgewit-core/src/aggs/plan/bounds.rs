//! The values that a request gives with an aggregation, as its field reads them: bounds, `missing`, and which values count.

use std::borrow::Cow;

use serde_json::Value;

use crate::{
    aggs::{
        include::Accept,
        render::java_double,
        request::{Agg, AggKind, RangeSpec},
        values::{Typed, Val, to_f64},
        zone::Zone,
    },
    date_format::{self, Fill},
    error::IndexError,
};

/// From where to where a range goes.
pub type Ends = (Option<f64>, Option<f64>);

/// Refuses a histogram without a usable interval.
pub(super) fn check_interval(agg: &Agg) -> Result<(), IndexError> {
    match &agg.kind {
        AggKind::Histogram { interval, .. } if *interval <= 0.0 => {
            Err(IndexError::illegal_argument(format!(
                "interval must be positive, got: {}",
                java_double(*interval)
            )))
        }
        AggKind::DateHistogram { interval: None, .. } => Err(IndexError::illegal_argument(
            "Invalid interval specified, must be non-null and non-empty",
        )),
        _ => Ok(()),
    }
}

/// Which values `include` and `exclude` of `agg` let through.
pub(super) fn accepted(agg: &Agg, typed: &Typed) -> Result<Option<Accept>, IndexError> {
    let (picks, is_rare) = match &agg.kind {
        AggKind::RareTerms(rare) => (&rare.picks, true),
        AggKind::Terms { options, .. } => (&options.picks, false),
        AggKind::Significant(asked) => (&asked.picks, true),
        _ => return Ok(None),
    };
    let picked = picks.as_ref().map(|picks| picks.on(&agg.name, typed));
    picked.transpose().map_err(|err| {
        if is_rare {
            // OpenSearch has the same words for it as for `terms`, but another type.
            IndexError::illegal_argument(err.reason)
        } else {
            err
        }
    })
}

/// Whether no document has a value for `agg`.
pub(super) fn is_missing(agg: &Agg, typed: &Typed) -> bool {
    *typed == Typed::Unmapped && agg.source.missing.is_none()
}

pub(super) fn no_ranges(agg: &Agg) -> IndexError {
    let name = &agg.name;
    IndexError::illegal_argument(format!(
        "No [ranges] specified for the [{name}] aggregation"
    ))
}

/// The aggregation's `missing` value as `typed` reads it.
pub(super) fn missing(agg: &Agg, typed: &Typed) -> Result<Option<Val>, IndexError> {
    let Some(value) = &agg.source.missing else {
        return Ok(agg.source.has_missing.then_some(Val::Nothing));
    };
    match (typed.read(value), typed.unreadable(value)) {
        (None, Some(refused)) => Err(refused),
        (read, _) => Ok(read),
    }
}

/// A `date_range` bound: epoch milliseconds as a number, or a date in `format` with date math (`now-1d/d`,
/// `2026-01-01||+1M`), read as local time in `zone`.
fn date_bound(value: &Value, format: &str, zone: &Zone) -> Result<Option<f64>, IndexError> {
    let Value::String(text) = value else {
        return Ok(value.as_f64());
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let millis = crate::date_math::resolve(text, format, now, false, zone)?;
    Ok(Some(to_f64(millis)))
}

/// A bound as a number: a date in the field's format (or date math), or a number.
pub(super) fn bound(value: &Value, date_format: Option<&str>) -> Option<f64> {
    if let (Some(format), Value::String(text)) = (date_format, value) {
        let millis = date_format::parse(format, text, Fill::Start)?;
        return to_f64(millis).into();
    }
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// The ends of the ranges `specs` of `agg`, which `zone` has the dates of if it asks for dates. `own` is the format of the field and
/// the type of the values; `number` reads any other end.
pub(super) fn asked_ranges(
    agg: &Agg,
    (specs, zone): (&[RangeSpec], Option<&Zone>),
    own: (Option<&str>, &Typed),
    number: impl Fn(&Value) -> Option<f64>,
) -> Result<Vec<Ends>, IndexError> {
    if specs.is_empty() {
        return Err(no_ranges(agg));
    }
    let given = agg.source.format.as_deref();
    let format = match own {
        (Some(own), _) => Some(date_format::for_field(given, own)),
        (None, Typed::Date(format)) if zone.is_some() => Some(Cow::from(format)),
        (None, _) => given.map(Cow::from),
    };
    let at = |value: &Value| match (zone, &format) {
        (Some(zone), Some(format)) => date_bound(value, format, zone),
        _ => match (number(value), value) {
            (None, Value::String(text)) => Err(match own.0 {
                Some(format) => crate::date_math::unparsable(text, format),
                None => IndexError::number_format(text),
            }),
            (number, _) => Ok(number),
        },
    };
    let end = |value: Option<&Value>| value.map_or(Ok(None), at);
    let ends = |spec: &RangeSpec| Ok((end(spec.from.as_ref())?, end(spec.to.as_ref())?));
    specs.iter().map(ends).collect()
}
