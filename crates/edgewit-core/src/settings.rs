//! The create body's `settings` (spec §4, ADR 0005, T-52).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    error::IndexError,
    mapping::{FieldType, Mappings},
};

const SHARDS: &str = "index.number_of_shards";
const REPLICAS: &str = "index.number_of_replicas";
const REFRESH_INTERVAL: &str = "index.refresh_interval";
/// Amazon OpenSearch Serverless's retention and timestamp settings (ADR 0012).
const RETENTION: &str = "index.data.retention";
const TIMESTAMP_FIELD: &str = "index.timestamp_field";
const DEFAULT_TIMESTAMP_FIELD: &str = "@timestamp";
const MAX_RETENTION_DAYS: u16 = 3650;

/// The settings an index stores. `number_of_shards` is always 1, so it is not stored (ADR 0005).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSettings {
    /// 0 or 1. There are no replicas; the value is only stored and reported.
    pub number_of_replicas: u8,
    /// Stored as given; it takes effect with documents (M3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_interval: Option<String>,
    /// `index.data.retention`: documents older than this many days (1 to 3650) are deleted (ADR 0012).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<u16>,
    /// `index.timestamp_field`: the top-level date field that gives a document's age; `@timestamp` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_field: Option<String>,
}

/// OpenSearch's default: one replica, no `refresh_interval` shown.
impl Default for IndexSettings {
    fn default() -> Self {
        Self {
            number_of_replicas: 1,
            refresh_interval: None,
            retention_days: None,
            timestamp_field: None,
        }
    }
}

impl IndexSettings {
    /// The field whose date gives a document's age: `timestamp_field`, `@timestamp` when unset.
    #[must_use]
    pub fn timestamp_field(&self) -> &str {
        self.timestamp_field
            .as_deref()
            .unwrap_or(DEFAULT_TIMESTAMP_FIELD)
    }

    /// Checks that retention, when set, has a top-level `date` field to read ages from in `mappings`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` naming the field.
    pub fn check_mappings(&self, mappings: &Mappings) -> Result<(), IndexError> {
        if self.retention_days.is_none() {
            return Ok(());
        }
        let field = self.timestamp_field();
        match mappings.properties.get(field) {
            Some(FieldType::Date(_)) => Ok(()),
            _ => Err(IndexError::illegal_argument(format!(
                "[{RETENTION}] needs the timestamp field [{field}] (set by [{TIMESTAMP_FIELD}]) mapped as a \
                 top-level date field"
            ))),
        }
    }

    /// How often the index refreshes (spec §3 D6): `refresh_interval`, `1s` when unset, `None` for `-1` (never).
    /// A value it cannot read counts as unset.
    #[must_use]
    pub fn refresh_every(&self) -> Option<Duration> {
        const DEFAULT: Duration = Duration::from_secs(1);
        let Some(text) = self.refresh_interval.as_deref() else {
            return Some(DEFAULT);
        };
        if text == "-1" {
            return None;
        }
        let split = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        let (digits, unit) = text.split_at(split);
        let Ok(n) = digits.parse::<u64>() else {
            return Some(DEFAULT);
        };
        Some(match unit {
            "nanos" => Duration::from_nanos(n),
            "micros" => Duration::from_micros(n),
            "ms" => Duration::from_millis(n),
            "s" => Duration::from_secs(n),
            "" if n == 0 => Duration::ZERO,
            "m" => Duration::from_secs(n.saturating_mul(60)),
            "h" => Duration::from_secs(n.saturating_mul(3600)),
            "d" => Duration::from_secs(n.saturating_mul(86_400)),
            _ => DEFAULT,
        })
    }

    /// Parses the create body's `settings` value, in plain, nested or `index.`-prefixed form.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for what it refuses (`settings_exception`, `illegal_argument_exception`), and
    /// `illegal_argument_exception` for what spec §4 refuses beyond OpenSearch.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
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
                RETENTION if value == "null" => settings.retention_days = None,
                RETENTION => settings.retention_days = Some(retention_days(&value)?),
                TIMESTAMP_FIELD => settings.timestamp_field = Some(value),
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

/// `index.data.retention` as a number of days, with Amazon OpenSearch Serverless's messages.
fn retention_days(value: &str) -> Result<u16, IndexError> {
    let days: i64 = value.parse().map_err(|_| {
        IndexError::illegal_argument("Data retention must be a valid integer representing days")
    })?;
    u16::try_from(days)
        .ok()
        .filter(|days| (1..=MAX_RETENTION_DAYS).contains(days))
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "Data retention days must be between 1 and {MAX_RETENTION_DAYS}"
            ))
        })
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
