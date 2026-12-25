//! Dates in a query.

use serde_json::Value;

use super::{Context, shard_error, text};
use crate::{
    aggs::zone::Zone,
    date_math,
    error::{ErrorKind, IndexError},
    fields,
    mapping::FieldType,
    moment::Unit,
};

/// A query value as the column of the date field `field` holds it.
pub(super) fn date(
    ctx: &Context<'_>,
    field: &FieldType,
    value: &Value,
    round_up: bool,
) -> Result<i64, IndexError> {
    let format = fields::date_format(field);
    dated(ctx.now, field, format, value, (round_up, &Zone::UTC)).map_err(|error| {
        // The root cause of a text that is no date is the parser's own error.
        if error.kind == ErrorKind::ParseException {
            error
        } else {
            shard_error(ctx, format!("failed to create query: {}", error.reason))
        }
    })
}

/// As [`date`], for a value in `format`; a partial date stands for its end when the first of the last is true, and is in
/// that zone.
pub(in crate::search) fn dated(
    now: i64,
    field: &FieldType,
    format: &str,
    value: &Value,
    (round_up, zone): (bool, &Zone),
) -> Result<i64, IndexError> {
    let moment = date_math::moment(&text(value), format, now, round_up, zone)?;
    Unit::of(field).unwrap_or(Unit::Millis).count(moment)
}
