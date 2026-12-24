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
        _ => Ok(java_number::parse_long(&written).map_or(Num::Float(number), Num::Int)),
    }
}
