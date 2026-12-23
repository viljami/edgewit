//! The settings changes of `CLUSTER_SETTINGS_CHANGED` and `INDEX_SETTINGS_CHANGED` events, as the plugin's
//! `buildSettingsChanges` lists them: each setting a request sets or removes, with its value before and after, and the
//! values of settings whose name holds `password`, `secret` or `token` redacted.

use serde_json::{Value, json};

/// What the plugin writes instead of a secret setting's value.
pub(super) const REDACTED: &str = "***REDACTED***";

/// The changes a request makes in `scope` (`persistent`, `transient` or `index`): each `(setting, new value)`, `None`
/// for a removal, with its value now from `current`.
#[must_use]
pub fn changes(
    scope: &str,
    new: &[(String, Option<String>)],
    current: impl Fn(&str) -> Option<String>,
) -> Vec<Value> {
    new.iter()
        .map(|(setting, value)| {
            let secret = is_secret(setting);
            let shown = |value: Option<String>| match value {
                Some(_) if secret => Value::from(REDACTED),
                Some(text) => Value::from(text),
                None => Value::Null,
            };
            json!({
                "setting": setting,
                "old_value": shown(current(setting)),
                "new_value": shown(value.clone()),
                "scope": scope,
                "operation": if value.is_some() { "set" } else { "removed" },
            })
        })
        .collect()
}

/// `isSecureSetting`'s fallback: a name that holds `password`, `secret` or `token`, in any case.
fn is_secret(setting: &str) -> bool {
    let lower = setting.to_ascii_lowercase();
    ["password", "secret", "token"]
        .iter()
        .any(|word| lower.contains(word))
}

#[cfg(test)]
mod tests;
