//! The numbers that queries compare number fields with, in JSON or in a string as Java reads one: `"007"` is 7.

use num_traits::AsPrimitive;
use serde_json::Value;

use super::{Context, shard_error, text};
use crate::{
    aggs::render::java_double,
    decimal,
    error::IndexError,
    fields::{self, Indexed},
    java_number,
    mapping::FieldType,
    search::column::Num,
    unsigned::{self, Unsigned},
};

/// The least number that is too much for a `long`.
const TWO_TO_63: f64 = 9_223_372_036_854_775_808.0;

/// A query value as the number that `field` indexes for it; `None` for a fraction in an `unsigned_long`, which holds none.
pub(super) fn indexed_number(
    ctx: &Context<'_>,
    field: &FieldType,
    value: &Value,
) -> Result<Option<Num>, IndexError> {
    if matches!(field, FieldType::UnsignedLong) {
        let read = unsigned_number(ctx, value)?;
        return Ok((!read.fraction).then_some(Num::of(read.whole)));
    }
    let number = number(ctx, field, value)?;
    if let (FieldType::Double, Num::Float(number)) = (field, number)
        && !number.is_finite()
    {
        return Err(infinite(ctx, field, number));
    }
    Ok(Some(match (field, number) {
        (FieldType::HalfFloat, Num::Float(n)) => decimal::half(n.as_()).map_or(number, Num::Float),
        _ => number,
    }))
}

/// OpenSearch's error for a `number` that `field` has no value for.
fn infinite(ctx: &Context<'_>, field: &FieldType, number: f64) -> IndexError {
    let (name, number) = (field.name(), java_double(number));
    shard_error(
        ctx,
        format!("failed to create query: [{name}] supports only finite values, but got [{number}]"),
    )
}

/// A query value on an `unsigned_long` field.
pub(super) fn unsigned_number(ctx: &Context<'_>, value: &Value) -> Result<Unsigned, IndexError> {
    unsigned::of(value).map_err(|refusal| {
        let why = unsigned::reason(&text(value), refusal);
        shard_error(ctx, format!("failed to create query: {why}"))
    })
}

/// A query value as a number of `field`, but no `unsigned_long`: a whole one, or one with a fraction. That of a `half_float` still has the digits of
/// a `float`, which a range compares with.
pub(super) fn number(
    ctx: &Context<'_>,
    field: &FieldType,
    value: &Value,
) -> Result<Num, IndexError> {
    let refused = |why: &str| shard_error(ctx, format!("failed to create query: {why}"));
    let written = text(value);
    let bad = || refused(&java_number::refusal(&written).reason);
    let number = match value {
        Value::Number(_) | Value::String(_) => java_number::parse_double(&written),
        _ => None,
    }
    .ok_or_else(bad)?;
    match field {
        // A range may be open to an infinity.
        FieldType::Double => Ok(Num::Float(number)),
        FieldType::Float => match fields::coerce(field, value) {
            Some(Indexed::Double(n)) => Ok(Num::Float(n)),
            _ => Err(infinite(ctx, field, number)),
        },
        FieldType::ScaledFloat(factor) if number.is_finite() => {
            Ok(Num::Float(factor.round(number)))
        }
        FieldType::HalfFloat => {
            let single: f32 = number.as_();
            match decimal::half(single) {
                Some(_) => Ok(Num::Float(single.into())),
                None => Err(infinite(ctx, field, number)),
            }
        }
        _ if !number.is_finite() => Err(bad()),
        _ => whole(field, value, number).map_err(|why| refused(&why)),
    }
}

/// Whether a query may compare `number` with a `field` of whole numbers; true for any other field.
#[must_use]
pub fn is_in_range(field: &FieldType, number: f64) -> bool {
    match field {
        // As a `double`, the most that a `long` holds is one more.
        FieldType::Long => (-TWO_TO_63..TWO_TO_63).contains(&number),
        FieldType::Integer | FieldType::Short | FieldType::Byte => {
            (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&number)
        }
        _ => true,
    }
}

/// `number`, which `value` says, for a `field` of whole numbers; the reason when no such field could hold it.
fn whole(field: &FieldType, value: &Value, number: f64) -> Result<Num, String> {
    let written = text(value);
    let is_long = matches!(field, FieldType::Long);
    // OpenSearch reads a `long` as a `BigDecimal`, and the others as a `double`.
    if is_long && value.is_string() && !java_number::is_decimal(&written) {
        return Err(java_number::not_a_number(&written));
    }
    let whole = java_number::parse_long(&written);
    if is_in_range(field, number) || is_long && whole.is_some() {
        return Ok(whole.map_or(Num::Float(number), Num::Int));
    }
    let name = if is_long { "a long" } else { "an integer" };
    let shown = match value {
        // The bytes of the text.
        Value::String(text) if !is_long => {
            let bytes: Vec<String> = text.bytes().map(|byte| format!("{byte:x}")).collect();
            format!("[{}]", bytes.join(" "))
        }
        _ if written.parse::<i128>().is_ok() => written,
        _ => java_double(number),
    };
    Err(format!("Value [{shown}] is out of range for {name}"))
}
