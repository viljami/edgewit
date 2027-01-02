//! `range` on each type of field.
//! <https://docs.opensearch.org/3.10/query-dsl/term/range/>

use std::ops::{Bound, RangeBounds};

use serde_json::Value;
use tantivy::query::EmptyQuery;

use super::{
    Compiled, Context,
    access::searched,
    boolean_value, column, dated, exists, not_an_ip,
    number::{number, unsigned_number},
    ranges, term, text, version,
};
use crate::{
    error::IndexError,
    fields,
    mapping::FieldType,
    moment::Unit,
    search::{
        column::{Num, Test},
        normalized,
        query::Range,
        term_pattern, uncreated,
    },
    unsigned::Unsigned,
};

/// The bounds of `range`, whose values `read` gives; its second argument is whether a partial date stands for its end.
pub(super) fn bounds<T>(
    range: &Range,
    read: impl Fn(&Value, bool) -> Result<T, IndexError>,
) -> Result<(Bound<T>, Bound<T>), IndexError> {
    let lower = match (&range.gt, &range.gte) {
        (Some(value), _) => Bound::Excluded(read(value, true)?),
        (None, Some(value)) => Bound::Included(read(value, false)?),
        (None, None) => Bound::Unbounded,
    };
    let upper = match (&range.lt, &range.lte) {
        (Some(value), _) => Bound::Excluded(read(value, false)?),
        (None, Some(value)) => Bound::Included(read(value, true)?),
        (None, None) => Bound::Unbounded,
    };
    Ok((lower, upper))
}

pub(super) fn range(ctx: &Context<'_>, range: &Range) -> Result<Compiled, IndexError> {
    let path = &range.field;
    if range.is_unbounded()
        && let Some(FieldType::Range(_)) = fields::lookup(ctx.mappings, path)
    {
        return Ok(exists(ctx, path, range.boost));
    }
    if ctx.mappings.is_version(path) {
        if range.is_unbounded() {
            return Ok(exists(ctx, path, range.boost));
        }
        return Ok(column(path, version::between(ctx, range)?, range.boost));
    }
    let is_date = fields::lookup(ctx.mappings, path)
        .and_then(Unit::of)
        .is_some();
    let field = match searched(ctx, path) {
        // A range without bounds is an `exists` query, and one of dates is first compared with the dates the index
        // has: both find nothing.
        Err(_) if range.is_unbounded() || is_date => return Ok(Box::new(EmptyQuery)),
        field => field?,
    };
    let Some(field) = field else {
        return Ok(Box::new(EmptyQuery));
    };
    if let FieldType::Range(ends) = field {
        return ranges::between(ctx, ends, range);
    }
    let test = match field {
        FieldType::Text(_)
        | FieldType::Completion(_)
        | FieldType::Binary(_)
        | FieldType::Hll(_)
            if range.is_unbounded() =>
        {
            return Ok(exists(ctx, path, range.boost));
        }
        FieldType::Text(_) => return Ok(term_pattern::between(ctx, range)),
        FieldType::Boolean => {
            let within = bounds(range, |value, _| boolean_value(ctx, value))?;
            let flags: Vec<bool> = [false, true]
                .into_iter()
                .filter(|flag| within.contains(flag))
                .collect();
            match flags[..] {
                [] => return Ok(Box::new(EmptyQuery)),
                [flag] => return term(ctx, path, &flag.into(), range.boost),
                _ => return Ok(exists(ctx, path, range.boost)),
            }
        }
        FieldType::Object(_) => return Ok(Box::new(EmptyQuery)),
        FieldType::GeoPoint
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
        | FieldType::Completion(_)
        | FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator
        | FieldType::Knn(_) => {
            let kind = field.name();
            return Err(uncreated::refused(
                ctx,
                format!("Field [{path}] of type [{kind}] does not support range queries"),
            ));
        }
        _ => within(ctx, field, range)?,
    };
    Ok(column(path, test, range.boost))
}

/// What a value of `field`, neither a text nor a boolean, must be to lie in `range`.
///
/// # Errors
///
/// OpenSearch's for a bound that is no value of the field.
pub(super) fn within(
    ctx: &Context<'_>,
    field: &FieldType,
    range: &Range,
) -> Result<Test, IndexError> {
    Ok(match field {
        FieldType::Keyword if ctx.mappings.is_version(&range.field) => {
            version::between(ctx, range)?
        }
        FieldType::Keyword => {
            let (lower, upper) = normalized::range(ctx.mappings, range).texts();
            Test::Text(lower, upper)
        }
        FieldType::Ip => {
            let (lower, upper) = bounds(range, |value, _| {
                crate::ip::encode(&text(value)).ok_or_else(|| not_an_ip(ctx, value))
            })?;
            Test::Text(lower, upper)
        }
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            let format = range.format.as_deref();
            let format = format.unwrap_or_else(|| fields::date_format(field));
            let (lower, upper) = bounds(range, |value, round_up| {
                dated(ctx.now, field, format, value, (round_up, &range.zone)).map(Num::Int)
            })?;
            Test::Between(lower, upper)
        }
        FieldType::UnsignedLong => {
            let (lower, upper) = bounds(range, |value, _| unsigned_number(ctx, value))?;
            // A fraction lies between its whole part and the next number.
            let lower = match lower {
                Bound::Included(read) if read.fraction => Bound::Excluded(read),
                lower => lower,
            };
            let upper = match upper {
                Bound::Excluded(read) if read.fraction => Bound::Included(read),
                upper => upper,
            };
            let number = |read: Unsigned| Num::of(read.whole);
            Test::Between(lower.map(number), upper.map(number))
        }
        _ => {
            let (lower, upper) = bounds(range, |value, _| number(ctx, field, value))?;
            Test::Between(lower, upper)
        }
    })
}
