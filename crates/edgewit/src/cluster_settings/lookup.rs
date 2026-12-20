//! Reading the cluster settings by name, for the parts of the node that act on them.

use std::sync::PoisonError;

use serde_json::Value;

use super::Store;

/// A setting's value as text, as it was set.
pub(super) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Store {
    /// A setting's value as text, the transient one over the persistent one; none when it is not set.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        values.get(name).map(text)
    }

    /// Every setting whose name starts with `prefix`, with its value as text, the transient one over the persistent
    /// one.
    #[must_use]
    pub fn starting_with(&self, prefix: &str) -> Vec<(String, String)> {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let mut names: Vec<&String> = values
            .persistent
            .keys()
            .chain(values.transient.keys())
            .filter(|name| name.starts_with(prefix))
            .collect();
        names.sort();
        names.dedup();
        names
            .into_iter()
            .filter_map(|name| values.get(name).map(|value| (name.clone(), text(value))))
            .collect()
    }
}
