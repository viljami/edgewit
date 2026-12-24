//! The `extended_bounds` and `hard_bounds` of a histogram as a shard reads them.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::{
    super::{
        decimal::Decimal,
        render::java_double,
        request::{Agg, AggKind},
        values::{Typed, to_f64, to_i64},
        zone::Zone,
    },
    Bounds, Frame,
};
use crate::{date_math, error::IndexError, java_number};

/// The first and the last value, or start of an interval, that has a bucket; none on a side without a limit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Span {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl Span {
    /// Whether it leaves nothing out.
    #[must_use]
    pub fn is_open(self) -> bool {
        self == Self::default()
    }

    /// The same with each bound as `of` gives it.
    #[must_use]
    pub fn map(self, of: impl Fn(f64) -> f64) -> Self {
        Self {
            min: self.min.map(&of),
            max: self.max.map(of),
        }
    }

    /// The part of a range in it, whose start is behind its end when there is none. `of` makes an end of a limit.
    pub fn narrowed<T: PartialOrd>(self, [low, high]: [T; 2], of: impl Fn(f64) -> T) -> [T; 2] {
        let min = self.min.map(&of).filter(|min| *min > low);
        let max = self.max.map(&of).filter(|max| *max < high);
        [min.unwrap_or(low), max.unwrap_or(high)]
    }
}

/// The `extended_bounds` and the `hard_bounds` of `agg`, on values read as `typed` and shown as `decimal`. Those of dates
/// are the starts of their intervals, whatever the `offset`.
///
/// # Errors
///
/// OpenSearch's for a bound that is no value of the field, for a minimum past the maximum, and for `extended_bounds` that
/// reach past the `hard_bounds`.
pub fn resolve(
    agg: &Agg,
    typed: &Typed,
    decimal: Option<&Decimal>,
) -> Result<[Span; 2], IndexError> {
    let (AggKind::Histogram { frame, .. } | AggKind::DateHistogram { frame, .. }) = &agg.kind
    else {
        return Ok([Span::default(); 2]);
    };
    let Frame { extended, hard, .. } = &**frame;
    let given = [("extended_bounds", extended), ("hard_bounds", hard)];
    let [inner, outer] = given.map(|(name, bounds)| {
        let bounds = bounds.as_ref();
        bounds.map_or(Ok(Span::default()), |bounds| {
            span(agg, name, bounds, typed, decimal)
        })
    });
    let (inner, outer) = (inner?, outer?);
    let past = inner
        .max
        .zip(outer.max)
        .is_some_and(|(inner, outer)| inner > outer);
    let before = inner
        .min
        .zip(outer.min)
        .is_some_and(|(inner, outer)| inner < outer);
    if let (true, Some(extended), Some(hard)) = (past || before, extended, hard) {
        let is_dates = agg.kind.rounding().is_some();
        return Err(IndexError::illegal_argument(format!(
            "Extended bounds have to be inside hard bounds, hard bounds: [{}], extended bounds: [{}]",
            shown(hard, ""),
            shown(extended, if is_dates { "" } else { "null" })
        )));
    }
    Ok([inner, outer])
}

/// `bounds`, called `name` in the request, as numbers.
fn span(
    agg: &Agg,
    name: &str,
    bounds: &Bounds,
    typed: &Typed,
    decimal: Option<&Decimal>,
) -> Result<Span, IndexError> {
    let Some(rounding) = agg.kind.rounding() else {
        return Ok(Span {
            min: bounds.min.as_f64(),
            max: bounds.max.as_f64(),
        });
    };
    let read = |bound: &Value| match bound {
        Value::String(text) => time(typed, decimal, rounding.zone, text).map(Some),
        bound => Ok(bound.as_f64().map(to_i64)),
    };
    let (min, max) = (read(&bounds.min)?, read(&bounds.max)?);
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(IndexError::illegal_argument(format!(
            "[{name}.min][{min}] cannot be greater than [{name}.max][{max}] for histogram aggregation [{}]",
            agg.name
        )));
    }
    let start = |millis| to_f64(rounding.bare(millis));
    Ok(Span {
        min: min.map(start),
        max: max.map(start),
    })
}

/// The bound `text` of a `date_histogram`, in milliseconds.
fn time(
    typed: &Typed,
    decimal: Option<&Decimal>,
    zone: &Zone,
    text: &str,
) -> Result<i64, IndexError> {
    let Typed::Date(format) = typed else {
        let number = match decimal {
            Some(decimal) => decimal.read(text),
            None => java_number::parse_double(text),
        };
        return number
            .map(to_i64)
            .ok_or_else(|| IndexError::number_format(text));
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let now = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
    date_math::resolve(text, format, now, false, zone)
}

/// `bounds` in an error, with `none` for a minimum left out.
fn shown(bounds: &Bounds, none: &str) -> String {
    let one = |bound: &Value, none: &str| match bound {
        Value::Null => none.to_owned(),
        Value::String(text) => text.clone(),
        Value::Number(number) if number.is_f64() => {
            java_double(number.as_f64().unwrap_or_default())
        }
        bound => bound.to_string(),
    };
    format!("{}--{}", one(&bounds.min, none), one(&bounds.max, none))
}

#[cfg(test)]
mod tests;
