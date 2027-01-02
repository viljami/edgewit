//! Clauses that ask for one value of a field, as tests of that value: what a `nested` query runs on columns with
//! ([`crate::search::nested::aligned`]).

use std::{ops::Bound, slice};

use serde_json::Value;

use super::{Context, access::searched, boolean_value, date, indexed_number, range, text};
use crate::{
    ip,
    mapping::FieldType,
    search::{
        column::{Num, Test},
        query::{Query, Range},
    },
};

/// The field that `query` asks for a value of, and the tests of which the value must pass one. `None` for another query,
/// for a field without a column of its values, and for a query with an error.
#[must_use]
pub fn tests<'a>(ctx: &Context<'_>, query: &'a Query) -> Option<(&'a str, Vec<Test>)> {
    let (path, values) = match query {
        Query::Term { field, value, .. } => (field, slice::from_ref(value)),
        Query::Terms { field, values, .. } => (field, &values[..]),
        Query::Range(Range { field, .. }) | Query::Exists { field, .. } => (field, &[][..]),
        Query::InBitmap(query) => (&query.field, &[][..]),
        _ => return None,
    };
    let field = searched(ctx, path).ok()??;
    // The columns of a `wildcard` or `flat_object` field hold more than its values.
    if ctx.mappings.type_name(path, field) != field.name() || ctx.mappings.target(path) != *path {
        return None;
    }
    let is_kept = !matches!(
        field,
        FieldType::Text(_)
            | FieldType::GeoShape(_)
            | FieldType::XyPoint
            | FieldType::XyShape(_)
            | FieldType::Range(_)
            | FieldType::Completion(_)
            | FieldType::Binary(_)
            | FieldType::Hll(_)
            | FieldType::RankFeature
            | FieldType::RankFeatures
            | FieldType::SparseVector
            | FieldType::Percolator
            | FieldType::Object(_)
    );
    let is_place = matches!(field, FieldType::GeoPoint) && !matches!(query, Query::Exists { .. });
    if !is_kept || is_place {
        return None;
    }
    let tests = match query {
        Query::Exists { .. } => vec![Test::Exists],
        Query::InBitmap(query) => vec![Test::In(query.numbers(ctx, field).ok()??)],
        Query::Range(range) if range.is_unbounded() || matches!(field, FieldType::Boolean) => {
            return None;
        }
        Query::Range(range) => vec![range::within(ctx, field, range).ok()?],
        _ => {
            let tests = values.iter().map(|value| equal(ctx, path, field, value));
            tests.collect::<Option<_>>()?
        }
    };
    Some((path, tests))
}

/// The test of a value equal to `value`.
fn equal(ctx: &Context<'_>, path: &str, field: &FieldType, value: &Value) -> Option<Test> {
    let only = |text: String| Test::Text(Bound::Included(text.clone()), Bound::Included(text));
    Some(match field {
        FieldType::Keyword => only(ctx.mappings.normalize(path, text(value))),
        FieldType::Ip => match ip::cidr(&text(value)) {
            Some((first, last)) => Test::Text(Bound::Included(first), Bound::Included(last)),
            None => only(ip::encode(&text(value))?),
        },
        FieldType::Boolean => Test::Bool(boolean_value(ctx, value).ok()?),
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            let bound = |round_up| {
                let at = date(ctx, field, value, round_up).ok()?;
                Some(Bound::Included(Num::Int(at)))
            };
            Test::Between(bound(false)?, bound(true)?)
        }
        _ => Test::AnyOf(
            indexed_number(ctx, field, value)
                .ok()?
                .into_iter()
                .collect(),
        ),
    })
}
