//! `version` (ADR 0390): a `keyword` that holds a version number ([`crate::semver`]). Its terms are the versions as they are
//! written, and its column has the text that orders them, which ranges, sorts and aggregations read.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/version/>
//!
//! Its name is kept in the field's options, as that of `wildcard` is.

use serde_json::Value;

use super::{
    FieldType, Mappings, copies, given,
    options::{self, Options},
    wildcard,
};
use crate::error::IndexError;

pub(super) const VERSION: &str = "version";

/// Reads `param` into `options`; `false` for one that the type does not have.
///
/// # Errors
///
/// OpenSearch's for a value that it refuses.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    name: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    match param {
        "index" | "doc_values" | "store" if value.is_null() => {
            Err(IndexError::mapper_parsing(format!(
                "[{param}] on mapper [{name}] of type [{VERSION}] must not have a [null] value"
            )))
        }
        // `GET` does not show these at their defaults.
        "doc_values" | "store" if given::flag(value)? == (param == "doc_values") => Ok(true),
        "index" | "doc_values" | "store" => options::leaf_param(options, path, param, value),
        copies::PARAM | given::META => {
            given::set(options, path, (name, &FieldType::Keyword), param, value)
        }
        // Read and forgotten by OpenSearch.
        "boost" | "similarity" => Ok(true),
        _ => Ok(false),
    }
}

/// Whether the field at `path` is one.
pub(super) fn is_marked(options: &Options, path: &str) -> bool {
    wildcard::marker(options, path) == Some(VERSION)
}

impl Mappings {
    /// Whether the field at `path` is a `version`.
    #[must_use]
    pub fn is_version(&self, path: &str) -> bool {
        is_marked(&self.options, path)
    }
}

#[cfg(test)]
mod tests;
