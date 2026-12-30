//! The body of `_resume`: where shards go on from.

use std::collections::BTreeMap;

use edgewit_core::{
    error::IndexError,
    settings::ingestion::{Ingestion, Start},
};
use serde::Deserialize;
use serde_json::{Map, Value};

/// Where one shard goes on from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reset {
    shard: u32,
    is_time: bool,
    /// The offset, the sequence number or the time, as sent.
    value: String,
}

impl Reset {
    /// What the `resets` tell shard `number`; the first one counts.
    pub(super) fn of(resets: &[Self], number: u32) -> Option<&Self> {
        resets.iter().find(|reset| reset.shard == number)
    }

    /// Where that is; `None` when its time is no number.
    fn start(&self) -> Option<Start> {
        if self.is_time {
            self.value.parse().ok().map(Start::Time)
        } else {
            Some(Start::Offset(self.value.clone()))
        }
    }

    /// Whether its value can be a place in the stream of `ingestion`.
    pub(super) fn fits(&self, ingestion: &Ingestion) -> bool {
        if self.is_time {
            self.value.parse::<i64>().is_ok()
        } else {
            ingestion.is_number(&self.value)
        }
    }

    pub(super) fn value(&self) -> &str {
        &self.value
    }
}

/// Where each shard that `resets` name goes; the first one counts.
pub(super) fn places(resets: &[Reset]) -> BTreeMap<u32, Start> {
    let places = resets.iter().rev();
    places
        .filter_map(|reset| Some((reset.shard, reset.start()?)))
        .collect()
}

/// Reads the body, which may be empty.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for one that it refuses.
pub(super) fn parse(body: &[u8]) -> Result<Vec<Reset>, IndexError> {
    if body.is_empty() {
        return Ok(Vec::new());
    }
    let mut values = serde_json::Deserializer::from_slice(body);
    let body = Value::deserialize(&mut values).map_err(|why| IndexError::parse(why.to_string()))?;
    let Value::Object(fields) = body else {
        return refused(format!("Expected START_OBJECT but got: {}", token(&body)));
    };
    let mut resets = Vec::new();
    for (name, value) in fields {
        if name != "reset_settings" {
            return refused(format!("Unexpected field: {name}"));
        }
        let Value::Array(list) = value else {
            return refused("Expected START_ARRAY for 'reset_settings'".to_owned());
        };
        for reset in list {
            let Value::Object(fields) = reset else {
                return refused(format!(
                    "Expected START_OBJECT for ResetSettings but got: {}",
                    token(&reset)
                ));
            };
            resets.push(one(&fields)?);
        }
    }
    Ok(resets)
}

/// Reads one entry of `reset_settings`.
fn one(fields: &Map<String, Value>) -> Result<Reset, IndexError> {
    let mut shard = None;
    let mut mode = None;
    let mut value = None;
    for (name, given) in fields {
        match name.as_str() {
            "shard" => {
                let text = text(given);
                shard = Some(
                    text.parse::<i32>()
                        .map_err(|_| IndexError::number_format(&text))?,
                );
            }
            "mode" => {
                let text = text(given).to_uppercase();
                if !["OFFSET", "TIMESTAMP"].contains(&text.as_str()) {
                    return refused(format!("Invalid value for 'mode': {}", self::text(given)));
                }
                mode = Some(text);
            }
            "value" => value = Some(text(given)),
            _ => return refused(format!("Unexpected field in ResetSettings: {name}")),
        }
    }
    let number = shard.and_then(|shard| u32::try_from(shard).ok());
    if let (Some(shard), Some(mode), Some(value)) = (number, &mode, &value) {
        return Ok(Reset {
            shard,
            is_time: mode == "TIMESTAMP",
            value: value.clone(),
        });
    }
    let or_null = |given: Option<String>| given.unwrap_or_else(|| "null".to_owned());
    refused(format!(
        "Missing required fields in ResetSettings: shard={}, mode={}, value={}",
        shard.unwrap_or(-1),
        or_null(mode),
        or_null(value)
    ))
}

/// A value as OpenSearch's parser gives its text.
fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// What OpenSearch's parser calls the start of `value`.
fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

fn refused<T>(why: String) -> Result<T, IndexError> {
    Err(IndexError::illegal_argument(why))
}

#[cfg(test)]
mod tests;
