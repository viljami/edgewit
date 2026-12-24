//! A `range` query as Lucene shows it.

use serde_json::Value;

use super::{ranges, text};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::query::Range,
};

/// The integer range a numeric field holds, for its open bounds.
pub(super) fn integer_bounds(field: &FieldType) -> Option<(i64, i64)> {
    Some(match field {
        FieldType::Long => (i64::MIN, i64::MAX),
        FieldType::Integer => (i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => (i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => (i8::MIN.into(), i8::MAX.into()),
        _ => return None,
    })
}

/// A number `field` between `low` and `high`, which its points and its doc values find.
pub(super) fn points(field: &str, low: &str, high: &str) -> String {
    format!(
        "IndexOrDocValuesQuery(indexQuery={field}:[{low} TO {high}], dvQuery={field}:[{low} TO {high}])"
    )
}

/// `range`, on a field of any type.
pub(super) fn range(mappings: &Mappings, range: &Range) -> String {
    let field = &range.field;
    if let Some(FieldType::Range(of)) = fields::lookup(mappings, field) {
        return ranges::range(mappings, of, range);
    }
    let bound = |value: &Option<Value>| value.as_ref().map(text);
    if let Some((min, max)) = fields::lookup(mappings, field).and_then(integer_bounds) {
        let number =
            |value: &Option<Value>| value.as_ref().and_then(|v| text(v).parse::<i64>().ok());
        let low = number(&range.gte)
            .or_else(|| number(&range.gt).map(|gt| gt.saturating_add(1)))
            .unwrap_or(min);
        let high = number(&range.lte)
            .or_else(|| number(&range.lt).map(|lt| lt.saturating_sub(1)))
            .unwrap_or(max);
        let (low, high) = (low.to_string(), high.to_string());
        return format!(
            "ApproximateScoreQuery(originalQuery={}, approximationQuery=Approximate({field}:[{low} TO {high}]))",
            points(field, &low, &high)
        );
    }
    let low = bound(&range.gte).or_else(|| bound(&range.gt));
    let high = bound(&range.lte).or_else(|| bound(&range.lt));
    let (open, close) = (
        if range.gt.is_some() { '{' } else { '[' },
        if range.lt.is_some() { '}' } else { ']' },
    );
    let shown = format!(
        "{field}:{open}{} TO {}{close}",
        low.as_deref().unwrap_or("*"),
        high.as_deref().unwrap_or("*")
    );
    let is_text = matches!(fields::lookup(mappings, field), Some(FieldType::Text(_)));
    if is_text || !mappings.has_doc_values(field) {
        return shown;
    }
    format!("IndexOrDocValuesQuery(indexQuery={shown}, dvQuery={shown})")
}
