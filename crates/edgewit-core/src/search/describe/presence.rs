//! `exists` queries and queries on fields that an index does not have, as Lucene shows them.

use super::REASON;
use crate::{
    fields, java_hash,
    mapping::{FieldType, Mappings},
    search::compile::{in_every_document, leaves},
};

/// What a query that finds nothing is shown as.
pub(in crate::search) fn nothing() -> String {
    format!("MatchNoDocsQuery(\"{REASON}\")")
}

/// Whether no field is at `path`, or an object, which only `exists` looks into.
pub(super) fn is_unmapped(mappings: &Mappings, path: &str) -> bool {
    let is_leaf = |field| !matches!(field, &FieldType::Object(_));
    !fields::lookup(mappings, path).is_some_and(is_leaf)
        && fields::metadata(path).is_none()
        && !mappings.is_joined(path)
}

/// A full-text query on such a field.
pub(super) fn unmapped(path: &str) -> String {
    format!("MatchNoDocsQuery(\"unmapped fields [{path}]\")")
}

/// An `exists` query on `path`: a field, an object, or a pattern.
pub(super) fn exists(mappings: &Mappings, path: &str) -> String {
    if in_every_document(path) {
        return "ConstantScore(*:*)".to_owned();
    }
    let mut found = leaves(mappings, path);
    if found.is_empty() {
        return if fields::metadata(path).is_some() {
            format!("ConstantScore({})", one(mappings, path))
        } else {
            nothing()
        };
    }
    java_hash::in_map_order(&mut found, |(leaf, _)| leaf);
    let each = found.iter().map(|(leaf, _)| one(mappings, leaf));
    let each: Vec<String> = if path.contains('*') {
        each.map(|shown| format!("ConstantScore({shown})"))
            .collect()
    } else {
        each.collect()
    };
    format!("ConstantScore({})", each.join(" "))
}

/// One field, looked for by its name in a document where it keeps neither doc values nor norms.
fn one(mappings: &Mappings, field: &str) -> String {
    let has_column = match fields::lookup(mappings, field) {
        Some(FieldType::Text(_)) => mappings.has_norms(field),
        _ => mappings.has_doc_values(field),
    };
    if has_column {
        format!("FieldExistsQuery [field={field}]")
    } else {
        format!("_field_names:{field}")
    }
}

#[cfg(test)]
mod tests;
