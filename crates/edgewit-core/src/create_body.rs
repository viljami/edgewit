//! The `PUT /{index}` create body (spec §4, ADR 0005): top-level keys, `settings`, `mappings` and `aliases`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use serde_json::{Map, Value};

use crate::{error::IndexError, mapping::Mappings, settings::IndexSettings};

/// What a create body defines. An absent key is its default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreateBody {
    pub settings: IndexSettings,
    pub mappings: Mappings,
}

impl CreateBody {
    /// Parses a create body. An empty body is the defaults.
    ///
    /// # Errors
    ///
    /// `parse_exception` for a body that is not a JSON object or has an unknown key, `illegal_argument_exception` for
    /// non-empty `aliases` or retention without its timestamp field (ADR 0012), the errors of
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
                "aliases" if value.as_object().is_some_and(Map::is_empty) => {}
                "aliases" => {
                    return Err(IndexError::illegal_argument(
                        "aliases are not supported by Edgewit",
                    ));
                }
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

#[cfg(test)]
mod tests;
