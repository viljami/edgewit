//! Queries on `version` fields (ADR 0390): on the words, on the column of what sorts them, or on either.

use serde_json::Value;

use super::{points::bytes, presence, text};
use crate::{mapping::Mappings, search::query::Range, semver::Version};

/// The name that OpenSearch gives the field at `path` with what sorts its versions.
fn sorting(path: &str) -> String {
    format!("{path}._normalized")
}

/// The query on the words, on the column, or on either, by what the field at `path` has.
fn either(mappings: &Mappings, path: &str, words: String, column: String) -> String {
    match (mappings.is_indexed(path), mappings.has_doc_values(path)) {
        (true, true) => format!("IndexOrDocValuesQuery(indexQuery={words}, dvQuery={column})"),
        (true, false) => words,
        _ => column,
    }
}

/// A `term` on the field at `path`; `None` for a field of another type.
pub(super) fn term(mappings: &Mappings, path: &str, value: &Value) -> Option<String> {
    mappings.is_version(path).then(|| {
        let (value, sorting) = (text(value), sorting(path));
        let coded = bytes(value.as_bytes());
        let column = format!("{sorting}:[{coded} TO {coded}]");
        either(mappings, path, format!("{path}:{value}"), column)
    })
}

/// The same of `terms`, which are `listed`.
pub(super) fn terms(mappings: &Mappings, path: &str, listed: &str) -> Option<String> {
    mappings.is_version(path).then(|| {
        let column = format!("{}:({listed})", sorting(path));
        either(mappings, path, format!("{path}:({listed})"), column)
    })
}

/// The same of a `range` with a bound.
pub(super) fn range(mappings: &Mappings, range: &Range) -> Option<String> {
    let path = &range.field;
    if !mappings.is_version(path) {
        return None;
    }
    if range.is_unbounded() {
        return Some(presence::exists(mappings, path));
    }
    let key = |bound: &Option<Value>| Some(Version::parse(&text(bound.as_ref()?)).ok()?.key());
    let [gt, gte, lt, lte] = [&range.gt, &range.gte, &range.lt, &range.lte].map(key);
    let (open, close) = (
        if gt.is_some() { "{" } else { "[" },
        if lt.is_some() { "}" } else { "]" },
    );
    let (lower, upper) = (gt.or(gte), lt.or(lte));
    let shown = |open: &str, close: &str, code: &dyn Fn(&String) -> String| {
        let end = |key: &Option<String>| key.as_ref().map_or_else(|| "*".to_owned(), code);
        format!(
            "{}:{open}{} TO {}{close}",
            sorting(path),
            end(&lower),
            end(&upper)
        )
    };
    let words = shown(open, close, &String::clone);
    // An end without a bound has a bracket among the words, and a brace in the column.
    let column = shown(
        if lower.is_none() { "{" } else { open },
        if upper.is_none() { "}" } else { close },
        &|key| bytes(key.as_bytes()),
    );
    Some(either(mappings, path, words, column))
}
