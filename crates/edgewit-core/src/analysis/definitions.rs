//! `index.analysis.*`: the analyzers, tokenizers, token filters and char filters an index defines, as they were given.
//! <https://docs.opensearch.org/3.10/analyzers/>

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::params::{Params, text};
use crate::error::IndexError;

/// The prefix of these settings.
pub const PREFIX: &str = "index.analysis.";

/// The settings by the part of their key after [`PREFIX`], such as `analyzer.my.tokenizer`. A value is a string or a
/// list of strings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definitions(BTreeMap<String, Value>);

impl Definitions {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Sets the setting `key`, or takes it out for `null`.
    pub fn set(&mut self, key: &str, value: &Value) {
        let value = match value {
            Value::Null => {
                self.0.remove(key);
                return;
            }
            Value::Array(items) => items.iter().map(|item| Value::from(text(item))).collect(),
            other => text(other).into(),
        };
        self.0.insert(key.to_owned(), value);
    }

    /// The settings as `GET` shows them: nested by the dots in their keys.
    #[must_use]
    pub fn render(&self) -> Value {
        crate::template::body::nest(&self.0)
    }

    /// What is defined under `group`, such as `tokenizer`: the settings of each component by its name.
    ///
    /// # Errors
    ///
    /// OpenSearch's `settings_exception` for a name without settings.
    pub fn components(&self, group: &str) -> Result<BTreeMap<&str, Params>, IndexError> {
        let mut components: BTreeMap<&str, Params> = BTreeMap::new();
        for (key, value) in &self.0 {
            let Some(rest) = key
                .strip_prefix(group)
                .and_then(|rest| rest.strip_prefix('.'))
            else {
                continue;
            };
            let Some((name, setting)) = rest.split_once('.') else {
                return Err(IndexError::settings(format!(
                    "Failed to get setting group for [{PREFIX}{group}.] setting prefix and setting [{PREFIX}{key}] \
                     because of a missing '.'"
                )));
            };
            components
                .entry(name)
                .or_default()
                .insert(setting, value.clone());
        }
        Ok(components)
    }
}

#[cfg(test)]
mod tests;
