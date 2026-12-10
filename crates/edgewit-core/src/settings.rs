//! The `PUT /{index}` create body (spec §4, ADR 0005, T-52): top-level keys, `settings` and `aliases`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::IndexError;

const SHARDS: &str = "index.number_of_shards";
const REPLICAS: &str = "index.number_of_replicas";
const REFRESH_INTERVAL: &str = "index.refresh_interval";

/// The settings an index stores. `number_of_shards` is always 1, so it is not stored (ADR 0005).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSettings {
    /// 0 or 1. There are no replicas; the value is only stored and reported.
    pub number_of_replicas: u8,
    /// Stored as given; it takes effect with documents (M3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_interval: Option<String>,
}

/// OpenSearch's default: one replica, no `refresh_interval` shown.
impl Default for IndexSettings {
    fn default() -> Self {
        Self {
            number_of_replicas: 1,
            refresh_interval: None,
        }
    }
}

impl IndexSettings {
    /// Parses a create body. An empty body is the defaults.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for what it refuses (`parse_exception`, `settings_exception`, `illegal_argument_exception`),
    /// and `illegal_argument_exception` for what spec §4 refuses beyond OpenSearch.
    pub fn from_create_body(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self::default());
        }
        let Value::Object(body) = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?
        else {
            return Err(IndexError::parse("request body must be a JSON object"));
        };
        let mut settings = Self::default();
        for (key, value) in &body {
            match key.as_str() {
                "settings" => settings = Self::from_settings(value)?,
                "aliases" if value.as_object().is_some_and(Map::is_empty) => {}
                "aliases" => {
                    return Err(IndexError::illegal_argument(
                        "aliases are not supported by Edgewit",
                    ));
                }
                // `mappings` stays an unknown key until T-53.
                _ => {
                    return Err(IndexError::parse(format!(
                        "unknown key [{key}] for create index"
                    )));
                }
            }
        }
        Ok(settings)
    }

    fn from_settings(value: &Value) -> Result<Self, IndexError> {
        let mut flat = Vec::new();
        flatten("", value, &mut flat);
        let mut settings = Self::default();
        for (key, value) in flat {
            let key = if key.starts_with("index.") {
                key
            } else {
                format!("index.{key}")
            };
            match key.as_str() {
                SHARDS => match at_least(SHARDS, &value, 1)? {
                    1 => {}
                    n => {
                        return Err(IndexError::illegal_argument(format!(
                            "Edgewit supports exactly one shard per index: [{SHARDS}] must be 1, got [{n}]"
                        )));
                    }
                },
                REPLICAS => {
                    settings.number_of_replicas = match at_least(REPLICAS, &value, 0)? {
                        n @ (0 | 1) => u8::try_from(n).unwrap_or(1),
                        n => {
                            return Err(IndexError::illegal_argument(format!(
                                "Edgewit supports [{REPLICAS}] 0 or 1, got [{n}]"
                            )));
                        }
                    };
                }
                REFRESH_INTERVAL => settings.refresh_interval = Some(value),
                _ => {
                    return Err(IndexError::settings(format!(
                        "unknown setting [{key}] please check that any required plugins are installed, or check the \
                         breaking changes documentation for removed settings"
                    )));
                }
            }
        }
        Ok(settings)
    }
}

/// Settings as OpenSearch reads them: nested objects join their keys with `.`, and every value is a string (a JSON
/// number `1` and `"1"` are the same setting).
fn flatten(prefix: &str, value: &Value, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let key = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&key, value, out);
            }
        }
        Value::String(text) => out.push((prefix.to_owned(), text.clone())),
        other => out.push((prefix.to_owned(), other.to_string())),
    }
}

/// An integer setting with OpenSearch's lower bound and its messages.
fn at_least(key: &str, value: &str, min: i64) -> Result<i64, IndexError> {
    let parsed: i64 = value.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Failed to parse value [{value}] for setting [{key}]"
        ))
    })?;
    if parsed < min {
        return Err(IndexError::illegal_argument(format!(
            "Failed to parse value [{value}] for setting [{key}] must be >= {min}"
        )));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests;
