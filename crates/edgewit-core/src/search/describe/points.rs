//! Numbers, dates, addresses and booleans as Lucene shows them: a value stands in its points as written, and in its doc
//! values as the number that sorts there (ADR 0261).

use num_traits::AsPrimitive;
use serde_json::Value;

use super::{columns, presence::exists, text};
use crate::{
    aggs::render::java_double,
    decimal,
    features::java_float,
    fields::{self, Indexed},
    ip,
    mapping::{FieldType, Mappings},
    ranges::End,
    search::{compile::dated, now, query::Range},
};

/// A range that no value of the field's type is in.
const NO_VALUES: &str = "MatchNoDocsQuery(\"\")";

/// A value of a field.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Point {
    /// A whole number, the steps of a `scaled_float`, or the milliseconds or nanoseconds of a date.
    Whole(i128),
    Double(f64),
    Float(f32),
    Half(f32),
    Address(u128),
}

impl Point {
    /// `value` in a query on `field`. A date takes the `format` and the time zone of `range`, and stands for its last
    /// moment with `round_up`.
    fn of(field: &FieldType, value: &Value, range: &Range, round_up: bool) -> Option<Self> {
        match field {
            FieldType::Date(_) | FieldType::DateNanos(_) => {
                let format = range.format.as_deref();
                let format = format.unwrap_or_else(|| fields::date_format(field));
                let read = dated(now(), field, format, value, (round_up, &range.zone));
                return read.ok().map(|moment| Self::Whole(moment.into()));
            }
            FieldType::Ip => return Self::address(&ip::encode(&text(value))?),
            _ => {}
        }
        let field = match field {
            FieldType::Short | FieldType::Byte => &FieldType::Integer,
            _ => field,
        };
        Some(match (field, fields::coerce(field, value)?) {
            (FieldType::ScaledFloat(factor), Indexed::Double(number)) => {
                Self::Whole(factor.steps(number).into())
            }
            (FieldType::Float, Indexed::Double(number)) => Self::Float(number.as_()),
            (_, Indexed::Double(number)) => Self::Double(number),
            (_, Indexed::Half(number)) => Self::Half(decimal::half(number)?.as_()),
            (_, Indexed::Long(number)) => Self::Whole(number.into()),
            (_, Indexed::Unsigned(number)) => Self::Whole(number.into()),
            _ => return None,
        })
    }

    fn address(indexed: &str) -> Option<Self> {
        u128::from_str_radix(indexed, 16).ok().map(Self::Address)
    }

    /// The least and the greatest value of `field`, which a range without a bound goes to.
    fn outermost(field: &FieldType) -> Option<[Self; 2]> {
        let whole = |low: i64, high: i64| [low, high].map(|end| Self::Whole(end.into()));
        Some(match field {
            FieldType::Long
            | FieldType::ScaledFloat(_)
            | FieldType::Date(_)
            | FieldType::DateNanos(_) => whole(i64::MIN, i64::MAX),
            // OpenSearch reads the smaller types as integers.
            FieldType::Integer | FieldType::Short | FieldType::Byte => {
                whole(i32::MIN.into(), i32::MAX.into())
            }
            FieldType::UnsignedLong => [0, u64::MAX].map(|end| Self::Whole(end.into())),
            FieldType::Double => [f64::NEG_INFINITY, f64::INFINITY].map(Self::Double),
            FieldType::Float => [f32::NEG_INFINITY, f32::INFINITY].map(Self::Float),
            FieldType::HalfFloat => [f32::NEG_INFINITY, f32::INFINITY].map(Self::Half),
            FieldType::Ip => [u128::MIN, u128::MAX].map(Self::Address),
            _ => return None,
        })
    }

    /// The value after this one, or before it.
    fn next(self, above: bool) -> Option<Self> {
        Some(match self {
            Self::Whole(number) if above => Self::Whole(number + 1),
            Self::Whole(number) => Self::Whole(number - 1),
            // Lucene has a zero below zero.
            Self::Double(0.0) if !above => Self::Double(-0.0),
            Self::Double(number) if above => Self::Double(number.next_up()),
            Self::Double(number) => Self::Double(number.next_down()),
            Self::Float(0.0) if !above => Self::Float(-0.0),
            Self::Float(number) if above => Self::Float(number.next_up()),
            Self::Float(number) => Self::Float(number.next_down()),
            Self::Half(number) => {
                let step = if above { 1 } else { -1 };
                Self::Half(half_of(half_bits(number) + step))
            }
            Self::Address(address) if above => Self::Address(address.checked_add(1)?),
            Self::Address(address) => Self::Address(address.checked_sub(1)?),
        })
    }

    /// The value as `field`'s ranges go on from it; `None` past the last.
    fn beyond(self, field: &FieldType, above: bool) -> Option<Self> {
        match (self, Self::outermost(field)) {
            (Self::Whole(number), Some([Self::Whole(least), Self::Whole(most)]))
                if number == if above { most } else { least } =>
            {
                None
            }
            _ => self.next(above),
        }
    }

    fn shown(self) -> String {
        match self {
            Self::Whole(number) => number.to_string(),
            Self::Double(number) => java_double(number),
            Self::Float(number) | Self::Half(number) if number.is_infinite() => {
                java_double(number.into())
            }
            Self::Float(number) | Self::Half(number) => java_float(number),
            Self::Address(address) => {
                let shown = End::Address(address).shown(&FieldType::Ip);
                shown.trim_start_matches('/').to_owned()
            }
        }
    }

    /// The value as doc values have it.
    fn column(self) -> String {
        match self {
            Self::Address(address) => bytes(&address.to_be_bytes()),
            _ => self.rank().0.to_string(),
        }
    }

    /// A number that sorts as the values of a field do, or an address.
    fn rank(self) -> (i128, u128) {
        let number = match self {
            Self::Whole(number) => number,
            Self::Double(number) => {
                let bits = number.to_bits().cast_signed();
                (bits ^ ((bits >> 63) & i64::MAX)).into()
            }
            Self::Float(number) => {
                let bits = number.to_bits().cast_signed();
                (bits ^ ((bits >> 31) & i32::MAX)).into()
            }
            Self::Half(number) => half_bits(number).into(),
            Self::Address(address) => return (0, address),
        };
        (number, 0)
    }
}

/// `[a 0 0 1]`: bytes as Lucene shows them.
pub(in crate::search) fn bytes(bytes: &[u8]) -> String {
    let each: Vec<String> = bytes.iter().map(|byte| format!("{byte:x}")).collect();
    format!("[{}]", each.join(" "))
}

/// The bits of a `half_float`, which sort as the numbers do.
fn half_bits(number: f32) -> i32 {
    let size = number.abs();
    let bits: i32 = if size.is_infinite() {
        0x7c00
    } else if size < 2_f32.powi(-14) {
        (size * 2_f32.powi(24)).as_()
    } else {
        (size.to_bits() >> 13).cast_signed() - (112 << 10)
    };
    if number.is_sign_negative() {
        !bits
    } else {
        bits
    }
}

/// The number of [`half_bits`].
fn half_of(sorted: i32) -> f32 {
    let bits = if sorted < 0 { !sorted } else { sorted };
    let size: f32 = if bits >= 0x7c00 {
        f32::INFINITY
    } else if bits < 1 << 10 {
        let steps: f32 = bits.as_();
        steps * 2_f32.powi(-24)
    } else {
        f32::from_bits((bits + (112 << 10)).cast_unsigned() << 13)
    };
    if sorted < 0 { -size } else { size }
}

/// The values of `field` from `low` to `high`, in its points and in its doc values, as far as it has them.
fn between(mappings: &Mappings, field: &str, [low, high]: [Point; 2]) -> String {
    let indexed = format!("{field}:[{} TO {}]", low.shown(), high.shown());
    let column = format!("{field}:[{} TO {}]", low.column(), high.column());
    both(mappings, field, indexed, column)
}

fn both(mappings: &Mappings, field: &str, indexed: String, column: String) -> String {
    match (mappings.is_indexed(field), mappings.has_doc_values(field)) {
        (true, true) => format!("IndexOrDocValuesQuery(indexQuery={indexed}, dvQuery={column})"),
        (false, true) => column,
        _ => indexed,
    }
}

/// [`between`], which OpenSearch can stop early when no other query is with it; `values` are those of the query.
fn approximate<'v>(
    mappings: &Mappings,
    field: &str,
    ends: [Point; 2],
    mut values: impl Iterator<Item = &'v Value>,
) -> String {
    let mut shown = between(mappings, field, ends);
    if !mappings.is_indexed(field) {
        return shown;
    }
    if values.any(|value| value.as_str().is_some_and(|text| text.contains("now"))) {
        shown = format!("DateRangeIncludingNowQuery({shown})");
    }
    let [low, high] = ends.map(Point::shown);
    format!(
        "ApproximateScoreQuery(originalQuery={shown}, approximationQuery=Approximate({field}:[{low} TO {high}]))"
    )
}

/// `range` on the field that it names; `None` when that has no points, or does not read a bound.
pub(super) fn range(mappings: &Mappings, range: &Range) -> Option<String> {
    let path = &range.field;
    let field = fields::lookup(mappings, path)?;
    if let FieldType::Boolean = field {
        return flags(mappings, range);
    }
    let [least, most] = Point::outermost(field)?;
    if range.is_unbounded() {
        return Some(exists(mappings, path));
    }
    let ends = match ends(field, range, [least, most]) {
        Ok(ends) => ends,
        Err(Miss::NoValue) => return Some(NO_VALUES.to_owned()),
        Err(Miss::Unread) => return None,
    };
    Some(if let FieldType::Ip = field {
        between(mappings, path, ends)
    } else {
        let bounds = [&range.gt, &range.gte, &range.lt, &range.lte];
        approximate(mappings, path, ends, bounds.into_iter().flatten())
    })
}

/// Why a bound is no value to begin with, or to end with.
enum Miss {
    /// The field does not read it.
    Unread,
    /// The field has no value past it.
    NoValue,
}

/// The first and the last value of `range`, which goes to the `outermost` of `field` where it has no bound.
fn ends(field: &FieldType, range: &Range, outermost: [Point; 2]) -> Result<[Point; 2], Miss> {
    let [least, most] = outermost;
    let low = match (&range.gt, &range.gte) {
        (Some(value), _) => past(field, value, range, true)?,
        (None, Some(value)) => inside(field, value, range, true)?,
        (None, None) => least,
    };
    let high = match (&range.lt, &range.lte) {
        (Some(value), _) => past(field, value, range, false)?,
        (None, Some(value)) => inside(field, value, range, false)?,
        (None, None) => most,
    };
    Ok([low, high])
}

/// The first value from `value` on, above it or below it, with `value` itself.
fn inside(field: &FieldType, value: &Value, range: &Range, above: bool) -> Result<Point, Miss> {
    let point = Point::of(field, value, range, !above).ok_or(Miss::Unread)?;
    if side(field, point, value).is_some_and(|side| side != above) {
        point.beyond(field, above).ok_or(Miss::NoValue)
    } else {
        Ok(point)
    }
}

/// The first value above `value`, or below it.
fn past(field: &FieldType, value: &Value, range: &Range, above: bool) -> Result<Point, Miss> {
    let point = Point::of(field, value, range, above).ok_or(Miss::Unread)?;
    if side(field, point, value) == Some(above) {
        Ok(point)
    } else {
        point.beyond(field, above).ok_or(Miss::NoValue)
    }
}

/// Whether `point` is above the number `value` whose fraction it lost, or below it; `None` when it lost nothing.
fn side(field: &FieldType, point: Point, value: &Value) -> Option<bool> {
    let Point::Whole(whole) = point else {
        return None;
    };
    let number = is_whole(field).then(|| fraction(value)).flatten()?;
    let whole: f64 = whole.as_();
    Some(whole > number)
}

/// The number `value`, when it has a decimal part.
fn fraction(value: &Value) -> Option<f64> {
    let number: f64 = text(value).trim().parse().ok()?;
    (number.fract() != 0.0).then_some(number)
}

/// Whether `field` cuts the fraction of a number off.
fn is_whole(field: &FieldType) -> bool {
    matches!(
        field,
        FieldType::Long
            | FieldType::Integer
            | FieldType::Short
            | FieldType::Byte
            | FieldType::UnsignedLong
    )
}

fn flags(mappings: &Mappings, range: &Range) -> Option<String> {
    let path = &range.field;
    if range.is_unbounded() {
        return Some(exists(mappings, path));
    }
    let flag = |value: &Value| match fields::coerce(&FieldType::Boolean, value)? {
        Indexed::Bool(flag) => Some(flag),
        _ => None,
    };
    let mut found = Vec::new();
    for one in [false, true] {
        let holds = |bound: &Option<Value>, keeps: fn(&bool, &bool) -> bool| match bound {
            Some(value) => flag(value).map(|bound| keeps(&one, &bound)),
            None => Some(true),
        };
        let is_in = holds(&range.gt, bool::gt)?
            && holds(&range.gte, bool::ge)?
            && holds(&range.lt, bool::lt)?
            && holds(&range.lte, bool::le)?;
        if is_in {
            found.push(one);
        }
    }
    Some(match found.as_slice() {
        [] => NO_VALUES.to_owned(),
        [one] => boolean(path, *one),
        _ => format!("FieldExistsQuery [field={path}]"),
    })
}

fn boolean(field: &str, flag: bool) -> String {
    format!("{field}:{}", if flag { 'T' } else { 'F' })
}

/// A `term` query for `value`; `None` when `path` has no points.
pub(super) fn term(mappings: &Mappings, path: &str, value: &Value) -> Option<String> {
    let field = fields::lookup(mappings, path)?;
    if !matches!(field, FieldType::Boolean) {
        Point::outermost(field)?;
    }
    if is_whole(field) && fraction(value).is_some() {
        let shown = value
            .as_str()
            .map_or_else(|| value.to_string(), |text| bytes(text.as_bytes()));
        return Some(format!(
            "MatchNoDocsQuery(\"Value [{shown}] has a decimal part\")"
        ));
    }
    Some(exact(mappings, path, field, value).unwrap_or_else(|| unread(path, field, value)))
}

fn exact(mappings: &Mappings, path: &str, field: &FieldType, value: &Value) -> Option<String> {
    let whole = Range::default();
    match field {
        FieldType::Boolean => match fields::coerce(field, value)? {
            Indexed::Bool(flag) => Some(boolean(path, flag)),
            _ => None,
        },
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            let low = Point::of(field, value, &whole, false)?;
            let high = Point::of(field, value, &whole, true)?;
            Some(approximate(
                mappings,
                path,
                [low, high],
                std::iter::once(value),
            ))
        }
        FieldType::Ip if text(value).contains('/') => {
            let (first, last) = ip::cidr(&text(value))?;
            let ends = [Point::address(&first)?, Point::address(&last)?];
            Some(between(mappings, path, ends))
        }
        _ => {
            let point = Point::of(field, value, &whole, false)?;
            Some(between(mappings, path, [point, point]))
        }
    }
}

/// What a lenient query finds for a `value` that `field` does not read.
fn unread(path: &str, field: &FieldType, value: &Value) -> String {
    let value = text(value);
    let cause = match field {
        FieldType::Boolean => format!(
            "illegal_argument_exception:[Can't parse boolean value [{value}], expected [true] or [false]]"
        ),
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            let format = fields::date_format(field);
            let why = format!("failed to parse date field [{value}] with format [{format}]");
            format!("parse_exception:[{why}: [{why}]]")
        }
        FieldType::Ip => {
            format!("illegal_argument_exception:['{value}' is not an IP string literal.]")
        }
        _ => format!("number_format_exception:[For input string: \"{value}\"]"),
    };
    format!("MatchNoDocsQuery(\"failed [{path}] query, caused by {cause}\")")
}

/// A `terms` query for `values`, as [`term`].
pub(super) fn terms(mappings: &Mappings, path: &str, values: &[Value]) -> Option<String> {
    let field = fields::lookup(mappings, path)?;
    let points = values
        .iter()
        .filter(|value| !is_whole(field) || fraction(value).is_none());
    let each: Option<Vec<String>> = points
        .clone()
        .map(|value| exact(mappings, path, field, value))
        .collect();
    let mut each = each?;
    match field {
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            return Some(format!("ConstantScore({})", each.join(" ")));
        }
        FieldType::Boolean => {
            each.sort_unstable();
            each.dedup();
            return Some(match each.as_slice() {
                [one] => one.clone(),
                _ => format!("FieldExistsQuery [field={path}]"),
            });
        }
        FieldType::Ip if each.len() == 1 => return each.pop(),
        _ if each.is_empty() => {
            return Some("MatchNoDocsQuery(\"All values have a decimal part\")".to_owned());
        }
        _ => {}
    }
    let sorted: Option<Vec<Point>> = points
        .map(|value| Point::of(field, value, &Range::default(), false))
        .collect();
    let mut sorted = sorted?;
    sorted.sort_by_key(|point| point.rank());
    sorted.dedup();
    let shown = |show: fn(Point) -> String| sorted.iter().copied().map(show).collect();
    let listed: Vec<String> = shown(Point::shown);
    let in_columns: Vec<String> = shown(Point::column);
    let indexed = format!("{path}:{{{}}}", listed.join(" "));
    let column = match field {
        FieldType::Ip => format!("{path}:({})", in_columns.join(" ")),
        // Lucene leaves the name of the field out.
        FieldType::UnsignedLong => format!(": [{}]", columns::in_table(in_columns).join(", ")),
        _ => format!("{path}: [{}]", columns::in_table(in_columns).join(", ")),
    };
    Some(both(mappings, path, indexed, column))
}

#[cfg(test)]
mod tests;
