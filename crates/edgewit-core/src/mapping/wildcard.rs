//! `wildcard` (ADR 0197): a `keyword` by another name. OpenSearch indexes it so that patterns with a `*` in front are fast;
//! Edgewit reads the words of a shard for a pattern, whatever the type.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/wildcard/>
//!
//! Its name is kept in the field's options, as that of `nested` is.

use serde_json::Value;

use super::{
    FieldType, Mappings,
    flat::FLAT,
    normalizer,
    options::{self, Options},
};
use crate::error::IndexError;

pub(super) const WILDCARD: &str = "wildcard";

/// Marks the `keyword` at `path` as a `wildcard`. `GET` shows its `doc_values` always, as OpenSearch does.
pub(super) fn mark(options: &mut Options, path: &str) {
    let given = options.entry(path.to_owned()).or_default();
    given.insert("type".to_owned(), WILDCARD.into());
    given.insert("doc_values".to_owned(), true.into());
}

/// The type of `field`, at `path`, as OpenSearch spells it.
pub(super) fn name_of(options: &Options, path: &str, field: &FieldType) -> &'static str {
    if is_marked(options, path) {
        WILDCARD
    } else {
        field.name()
    }
}

/// Whether the field at `path` is one.
pub(super) fn is_marked(options: &Options, path: &str) -> bool {
    let kind = options.get(path).and_then(|given| given.get("type"));
    kind.is_some_and(|kind| kind == WILDCARD)
}

/// Reads `param` into `options`; `false` for one that the type does not have.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    name: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    match param {
        "normalizer" => normalizer::set(options, path, name, param, value),
        "ignore_above" | "doc_values" => options::leaf_param(options, path, param, value),
        // It is always indexed and never stored, whatever these say.
        "index" | "store" => Ok(value.is_boolean()),
        _ => Ok(false),
    }
}

impl Mappings {
    /// The type of the field at `path` as OpenSearch spells it.
    #[must_use]
    pub fn type_name(&self, path: &str, field: &FieldType) -> &'static str {
        if self.flat(path).is_some() {
            FLAT
        } else {
            name_of(&self.options, path, field)
        }
    }
}

#[cfg(test)]
mod tests;
