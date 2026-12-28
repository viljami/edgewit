//! The cluster settings `logger.<name>` (ADR 0455): how much a part of the server writes to the log. The names are
//! `_root` for everything, OpenSearch's for what Edgewit has too, and Edgewit's modules with dots, such as
//! `edgewit.insights`.

use edgewit_core::error::{ErrorKind, IndexError};
use serde_json::Value;
use tracing::level_filters::LevelFilter;

use super::requests;
use crate::error::OpenSearchError;

const PREFIX: &str = "logger.";

/// OpenSearch's name for the level that a node starts with, which its configuration sets.
const AT_START: &str = "logger.level";

/// Whether the setting `name` is one of these.
pub(crate) fn is_setting(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// The part of the server that the setting `name` is for, as its lines of the log name it.
fn target(name: &str) -> Option<String> {
    let name = name.strip_prefix(PREFIX)?;
    match name {
        "_root" => Some(String::new()),
        "org.opensearch" | "edgewit" => Some("edgewit".to_owned()),
        "org.opensearch.http" | "org.opensearch.http.HttpTracer" => {
            Some(requests::TARGET.to_owned())
        }
        name => {
            let is_ours = name.starts_with("edgewit.") || name.starts_with("edgewit_");
            is_ours.then(|| name.replace('.', "::"))
        }
    }
}

/// The level that OpenSearch calls `name`.
fn level(name: &str) -> Option<LevelFilter> {
    Some(match name.to_ascii_uppercase().as_str() {
        "OFF" => LevelFilter::OFF,
        "FATAL" | "ERROR" => LevelFilter::ERROR,
        "WARN" => LevelFilter::WARN,
        "INFO" => LevelFilter::INFO,
        "DEBUG" => LevelFilter::DEBUG,
        "TRACE" | "ALL" => LevelFilter::TRACE,
        _ => return None,
    })
}

/// The part of the server that the setting `name` is for, and its level.
pub(super) fn read(name: &str, value: &str) -> Option<(String, LevelFilter)> {
    Some((target(name)?, level(value)?))
}

/// Refuses a `name` that is no part of the server, and a `value` that is no level. `section` is that of the request.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check(section: &str, name: &str, value: &Value) -> Result<Value, OpenSearchError> {
    let refused = |why: &str| {
        let reason = format!("{section} setting [{name}], {why}");
        Err(IndexError::of(ErrorKind::SettingsException, reason).into())
    };
    if name == AT_START {
        return refused("not dynamically updateable");
    }
    if target(name).is_none() {
        return refused("not recognized");
    }
    if value.is_null() {
        return Ok(Value::Null);
    }
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    if level(&text).is_none() {
        let reason = format!("Unknown level constant [{}].", text.to_uppercase());
        return Err(OpenSearchError::illegal_argument(reason));
    }
    Ok(text.into())
}

#[cfg(test)]
mod tests;
