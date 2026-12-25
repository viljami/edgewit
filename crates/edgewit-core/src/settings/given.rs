//! The settings of a request body, by their whole names.

use serde_json::Value;

use crate::analysis::definitions;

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
