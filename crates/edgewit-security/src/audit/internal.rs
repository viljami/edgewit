//! The security configuration as the plugin's compliance events show it: one document per configuration type in the
//! security index (`internalusers`, `roles`, `rolesmapping`, `actiongroups`, `tenants`, `audit`), its content the type's
//! configuration with its `_meta`, and password hashes in `internalusers` shown as `__HASH__`.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

/// The security index the plugin's events name.
pub const SECURITY_INDEX: &str = ".opendistro_security";

/// The configuration version of every document.
const CONFIG_VERSION: u64 = 2;

/// The plugin's `HASH_REGEX_PATTERN`: bcrypt, PBKDF2 and Argon2 hashes.
static HASH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\$2[ayb]\$.{56}",
        r"|\$\d+\$\d+\$[A-Za-z0-9+/]+={0,2}\$[A-Za-z0-9+/]+={0,2}",
        r"|\$argon2(?:id|i|d)\$v=\d+\$(?:[a-z]+=\d+,?)+\$[A-Za-z0-9+/]+={0,2}\$[A-Za-z0-9+/]+={0,2}",
    ))
    .unwrap_or_else(|err| unreachable!("the hash pattern is valid: {err}"))
});

/// The documents whose content differs between `before` and `after`, two configurations each as an object of
/// configuration types: `(type, content before, content after)`.
#[must_use]
pub fn changed(before: &Value, after: &Value) -> Vec<(String, String, String)> {
    let empty = Map::new();
    let (old, new) = (
        before.as_object().unwrap_or(&empty),
        after.as_object().unwrap_or(&empty),
    );
    new.iter()
        .filter(|(kind, entries)| old.get(*kind) != Some(*entries))
        .map(|(kind, entries)| {
            let old_entries = old.get(kind).cloned().unwrap_or_else(|| json!({}));
            (
                kind.clone(),
                document(kind, &old_entries),
                document(kind, entries),
            )
        })
        .collect()
}

/// The content of the document of configuration `kind` with `entries`: its `_meta`, then the entries.
#[must_use]
pub fn document(kind: &str, entries: &Value) -> String {
    let mut text = format!(r#"{{"_meta":{{"type":"{kind}","config_version":{CONFIG_VERSION}}}"#);
    if let Some(entries) = entries.as_object() {
        for (name, value) in entries {
            text.push(',');
            text.push_str(&Value::from(name.as_str()).to_string());
            text.push(':');
            text.push_str(&value.to_string());
        }
    }
    text.push('}');
    text
}

/// `text` of document `id` in `index`, with the password hashes of `internalusers` in the security index replaced.
#[must_use]
pub fn redact(index: &str, id: &str, text: String) -> String {
    if index == SECURITY_INDEX && id == "internalusers" {
        HASH.replace_all(&text, "__HASH__").into_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests;
