//! `wildcard` (ADR 0197): a `keyword` by another name. OpenSearch indexes it so that patterns with a `*` in front are fast;
//! Edgewit reads the words of a shard for a pattern, whatever the type.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/wildcard/>
//!
//! Its name is kept in the field's options, as that of `nested` is.

use serde_json::Value;

use super::{
    FieldType, Mappings,
    constant::CONSTANT,
    flat::FLAT,
    join::{JOIN, PARENT},
    normalizer,
    options::{self, Options},
    token_count::{self, TOKEN_COUNT},
    version::VERSION,
};
use crate::error::IndexError;

pub(super) const WILDCARD: &str = "wildcard";

/// The field that a type kept in the options, `kind`, is one of, marked at `path`; `None` for the other types.
pub(super) fn mark(options: &mut Options, path: &str, kind: &str) -> Option<FieldType> {
    let field = match kind {
        WILDCARD | CONSTANT | JOIN | VERSION => FieldType::Keyword,
        TOKEN_COUNT => FieldType::Integer,
        _ => return None,
    };
    let given = options.entry(path.to_owned()).or_default();
    given.insert("type".to_owned(), kind.into());
    if kind == WILDCARD {
        // `GET` shows it always, as OpenSearch does.
        given.insert("doc_values".to_owned(), true.into());
    }
    if kind == VERSION {
        given.insert("index".to_owned(), true.into());
    }
    Some(field)
}

/// The type of `field`, at `path`, as OpenSearch spells it.
pub(super) fn name_of(options: &Options, path: &str, field: &FieldType) -> &'static str {
    match marker(options, path) {
        Some(WILDCARD) => WILDCARD,
        Some(TOKEN_COUNT) => TOKEN_COUNT,
        Some(CONSTANT) => CONSTANT,
        Some(JOIN) => JOIN,
        Some(PARENT) => PARENT,
        Some(VERSION) => VERSION,
        _ => field.name(),
    }
}

/// The name of a type that the options of the field at `path` keep.
pub(super) fn marker<'a>(options: &'a Options, path: &str) -> Option<&'a str> {
    options.get(path)?.get("type")?.as_str()
}

/// Whether the field at `path` is one.
pub(super) fn is_marked(options: &Options, path: &str) -> bool {
    marker(options, path) == Some(WILDCARD)
}

impl Mappings {
    /// Whether the field at `path` is a `wildcard`.
    #[must_use]
    pub fn is_wildcard(&self, path: &str) -> bool {
        is_marked(&self.options, path)
    }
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
    /// The type of the field at `path` as OpenSearch spells it to those who search it: a `token_count` is an `integer`.
    #[must_use]
    pub fn type_name(&self, path: &str, field: &FieldType) -> &'static str {
        if self.flat(path).is_some() {
            FLAT
        } else if token_count::is_marked(&self.options, path) {
            field.name()
        } else {
            name_of(&self.options, path, field)
        }
    }
}

#[cfg(test)]
mod tests;
