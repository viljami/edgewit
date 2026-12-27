//! The settings of a request body, by their whole names.

use serde_json::Value;

use super::IndexSettings;
use crate::{analysis::definitions, error::IndexError};

/// The settings of a request, and what is wrong with them.
pub struct Given {
    pub settings: IndexSettings,
    /// The settings that cannot be read, by name, and why.
    pub wrong: Vec<(String, IndexError)>,
    /// Those that only OpenSearch itself may set.
    pub private: Vec<String>,
}

/// The errors of several settings as OpenSearch gives them: the first, with the others as `suppressed`.
pub fn joined(wrong: Vec<(String, IndexError)>) -> Option<IndexError> {
    let mut errors = wrong.into_iter().map(|(_, error)| error);
    let first = errors.next()?;
    Some(first.suppressing(errors.collect()))
}

/// `value`'s settings with `index.`-prefixed keys; `None` for a JSON `null`.
pub fn flat(value: &Value) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    flatten("", value, &mut out);
    out.into_iter()
        .map(|(key, value)| {
            let key = if key.starts_with("index.") {
                key
            } else {
                format!("index.{key}")
            };
            (key, value)
        })
        .collect()
}

/// The settings of `value` under `index.analysis.`, by the rest of their keys.
pub fn analysis(value: &Value) -> Vec<(String, Value)> {
    crate::template::body::flatten(value)
        .into_iter()
        .filter_map(|(key, value)| {
            let key = key.strip_prefix(definitions::PREFIX)?;
            Some((key.to_owned(), value))
        })
        .collect()
}

/// Settings as OpenSearch reads them: nested objects join their keys with `.`, and every value is a string (a JSON
/// number `1` and `"1"` are the same setting).
fn flatten(prefix: &str, value: &Value, out: &mut Vec<(String, Option<String>)>) {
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
        Value::String(text) => out.push((prefix.to_owned(), Some(text.clone()))),
        Value::Null => out.push((prefix.to_owned(), None)),
        other => out.push((prefix.to_owned(), Some(other.to_string()))),
    }
}
