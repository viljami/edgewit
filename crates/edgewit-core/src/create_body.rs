//! The `PUT /{index}` create body (spec §4, ADR 0005): top-level keys, `settings`, `mappings` and `aliases`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{
    alias::{self, Alias},
    error::IndexError,
    mapping::Mappings,
    settings::IndexSettings,
};

/// What a create body defines. An absent key is its default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreateBody {
    pub settings: IndexSettings,
    pub mappings: Mappings,
    pub aliases: BTreeMap<String, Alias>,
}

impl CreateBody {
    /// Parses a create body. An empty body is the defaults.
    ///
    /// # Errors
    ///
    /// `parse_exception` for a body that is not a JSON object or has an unknown key, the errors of
    /// [`alias::parse_map`], `illegal_argument_exception` for retention without its timestamp field (ADR 0012), the errors of
    /// [`IndexSettings::parse`], and those of [`Mappings::parse`] wrapped as OpenSearch wraps them (`Failed to parse
    /// mapping [_doc]: ...`, the mapper's message as the root cause).
    pub fn parse(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self::default());
        }
        let Value::Object(body) = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?
        else {
            return Err(IndexError::parse("request body must be a JSON object"));
        };
        let mut parsed = Self::default();
        for (key, value) in &body {
            match key.as_str() {
                "settings" => parsed.settings = IndexSettings::parse(value)?,
                "mappings" => {
                    parsed.mappings = Mappings::parse(value)
                        .map_err(|err| err.wrapped("Failed to parse mapping [_doc]: "))?;
                }
                "aliases" => parsed.aliases = alias::parse_map(value)?,
                _ => {
                    return Err(IndexError::parse(format!(
                        "unknown key [{key}] for create index"
                    )));
                }
            }
        }
        parsed.settings.check_mappings(&parsed.mappings)?;
        Ok(parsed)
    }
}

/// Warns when the create body `merged` (with its templates) leaves `dynamic` to the default: Edgewit 3.0 changes it
/// from `strict` to OpenSearch's `true`.
pub fn warn_default_dynamic(name: &str, merged: &[u8]) {
    if !names_dynamic(merged) {
        tracing::warn!(
            "index [{name}] is created with dynamic: strict, the default until Edgewit 3.0, which defaults to true as \
             OpenSearch does; set dynamic in the mappings or a template to keep strict"
        );
    }
}

/// Whether the create body `merged` sets the root `dynamic` of its mappings.
#[must_use]
pub fn names_dynamic(merged: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(merged)
        .is_ok_and(|body| body.pointer("/mappings/dynamic").is_some())
}

#[cfg(test)]
mod tests;
