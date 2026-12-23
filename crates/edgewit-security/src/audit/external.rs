//! The body of a `COMPLIANCE_EXTERNAL_CONFIG` event, as the plugin's `logExternalConfig` builds it: the settings the
//! node started with (`opensearch_yml`), its environment (`os_environment`), its `java_properties`, of which Edgewit has
//! none, and a SHA-256 over the three.
//!
//! The plugin shows every value, so the initial admin password ends up in the audit log. Here a value that may be a
//! secret shows as `***REDACTED***`, as `CLUSTER_SETTINGS_CHANGED` shows it in both.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use super::settings::REDACTED;

/// What the name of a secret holds, in any case. A name that only looks like one (`encryption.key_file`) is hidden too.
const SECRET_NAMES: [&str; 8] = [
    "pass",
    "secret",
    "token",
    "key",
    "salt",
    "credential",
    "webhook",
    "authorization",
];

/// What stands before a secret inside a value, in any case: `-Dstore.password=…`, `Server=db;Password=…`.
const SECRET_PARTS: [&str; 3] = ["password=", "secret=", "token="];

/// The body for a node started with `settings` (nested objects) in the environment `env`.
#[must_use]
pub fn body(settings: &Value, env: &[(String, String)]) -> Value {
    let env: Map<String, Value> = env
        .iter()
        .map(|(name, value)| (name.clone(), shown(name, &Value::from(value.as_str()))))
        .collect();
    let mut configuration = json!({
        "opensearch_yml": shown("", settings),
        "os_environment": env,
        "java_properties": {},
    });
    configuration["sha256_checksum"] = checksum(&configuration).into();
    json!({ "external_configuration": configuration })
}

/// `value` of the setting `name` (dotted) with secrets hidden, and every other value as text, as the plugin's
/// `Settings` hold them.
fn shown(name: &str, value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(field, value)| (field.clone(), shown(&format!("{name}.{field}"), value)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(|item| shown(name, item)).collect(),
        Value::Null => Value::Null,
        Value::String(text) => text_shown(name, text),
        other => text_shown(name, &other.to_string()),
    }
}

fn text_shown(name: &str, text: &str) -> Value {
    let holds = |text: &str, words: &[&str]| {
        let lower = text.to_ascii_lowercase();
        words.iter().any(|word| lower.contains(word))
    };
    let secret = holds(name, &SECRET_NAMES)
        || holds(text, &SECRET_PARTS)
        || text.contains("PRIVATE KEY")
        || has_login(text);
    if secret { REDACTED } else { text }.into()
}

/// Whether a URL in `text` holds a user or a password: `https://user:password@host`.
fn has_login(text: &str) -> bool {
    text.split("://").skip(1).any(|rest| {
        rest.split('/')
            .next()
            .is_some_and(|host| host.contains('@'))
    })
}

/// SHA-256 of the compact JSON of `configuration`, in lowercase hex.
fn checksum(configuration: &Value) -> String {
    Sha256::digest(configuration.to_string())
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests;
