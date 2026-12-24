//! Queries on a field of ranges as Lucene shows them (ADR 0224).

use serde_json::Value;

use super::constant_exists;
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::{
        compile::ranges::{around, ends},
        now,
        query::Range,
    },
};

/// `range` on the field that it names, whose ranges have ends of the type `of`; its bounds have been read before.
pub(super) fn range(mappings: &Mappings, of: &FieldType, range: &Range) -> String {
    let path = &range.field;
    if range.is_unbounded() {
        return constant_exists(mappings, path);
    }
    let Ok([low, high]) = ends(now(), of, range) else {
        return path.clone();
    };
    let indexed = if low.code() > high.code() {
        "MatchNoDocsQuery(\"range didn't intersect anything\")".to_owned()
    } else {
        format!("{path}:<ranges:[{} : {}]>", low.shown(of), high.shown(of))
    };
    if !mappings.has_doc_values(path) {
        return indexed;
    }
    format!(
        "IndexOrDocValuesQuery(indexQuery={indexed}, dvQuery=BinaryDocValuesRangeQuery(fieldName=,from={},to={}))",
        low.shown(of),
        high.shown(of)
    )
}

/// A `term` query for `value` on `field`, when that is a field of ranges.
pub(super) fn term(mappings: &Mappings, field: &str, value: &Value) -> Option<String> {
    let Some(FieldType::Range(of)) = fields::lookup(mappings, field) else {
        return None;
    };
    Some(range(mappings, of, &around(field, value, 1.0)))
}

/// A `terms` query for `values` on `field`, when that is a field of ranges.
pub(super) fn terms(mappings: &Mappings, field: &str, values: &[Value]) -> Option<String> {
    let shown: Option<Vec<String>> = values
        .iter()
        .map(|value| term(mappings, field, value))
        .collect();
    shown
        .filter(|shown| !shown.is_empty())
        .map(|shown| format!("ConstantScore({})", shown.join(" ")))
}

#[cfg(test)]
mod tests;
