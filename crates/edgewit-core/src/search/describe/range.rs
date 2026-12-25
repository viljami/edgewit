//! A `range` query as Lucene shows it.

use serde_json::Value;

use super::{points, ranges, text};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::query::Range,
};

/// `range`, on a field of any type.
pub(super) fn range(mappings: &Mappings, range: &Range) -> String {
    let field = &range.field;
    if let Some(FieldType::Range(of)) = fields::lookup(mappings, field) {
        return ranges::range(mappings, of, range);
    }
    let bound = |value: &Option<Value>| value.as_ref().map(text);
    if let Some(shown) = points::range(mappings, range) {
        return shown;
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
    if is_text || !mappings.has_doc_values(field) || !mappings.is_indexed(field) {
        return shown;
    }
    format!("IndexOrDocValuesQuery(indexQuery={shown}, dvQuery={shown})")
}
