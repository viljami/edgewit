//! `index.analysis.*`: the analyzers, tokenizers, token filters and char filters an index defines, as they were given.
//! <https://docs.opensearch.org/3.10/analyzers/>

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::params::{Params, text};
use crate::{
    error::IndexError,
    synonyms::{self, Sets},
};

/// The prefix of these settings.
pub const PREFIX: &str = "index.analysis.";

/// The settings by the part of their key after [`PREFIX`], such as `analyzer.my.tokenizer`. A value is a string or a
/// list of strings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Definitions {
    settings: BTreeMap<String, Value>,
    /// The synonyms sets that the filters may name. Without them, a set has no rules yet.
    #[serde(skip)]
    sets: Option<Arc<Sets>>,
    /// Whether files count as empty.
    #[serde(skip)]
    without_files: bool,
}

impl Definitions {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
    }

    /// Sets the setting `key`, or takes it out for `null`.
    pub fn set(&mut self, key: &str, value: &Value) {
        let value = match value {
            Value::Null => {
                self.settings.remove(key);
                return;
            }
            Value::Array(items) => items.iter().map(|item| Value::from(text(item))).collect(),
            other => text(other).into(),
        };
        self.settings.insert(key.to_owned(), value);
    }

    /// The settings as `GET` shows them: nested by the dots in their keys.
    #[must_use]
    pub fn render(&self) -> Value {
        crate::template::body::nest(&self.settings)
    }

    /// What is defined under `group`, such as `tokenizer`: the settings of each component by its name.
    ///
    /// # Errors
    ///
    /// OpenSearch's `settings_exception` for a name without settings.
    pub fn components(&self, group: &str) -> Result<BTreeMap<&str, Params>, IndexError> {
        let mut components: BTreeMap<&str, Params> = BTreeMap::new();
        for (key, value) in &self.settings {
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
                .or_insert_with(|| Params::of_index(self.without_files))
                .insert(setting, value.clone());
        }
        Ok(components)
    }

    /// The synonyms sets that the filters name.
    #[must_use]
    pub fn set_names(&self) -> BTreeSet<String> {
        let settings = self.settings.iter();
        settings
            .filter(|(key, _)| {
                key.starts_with("filter.") && key.ends_with(&format!(".{}", synonyms::PARAM))
            })
            .map(|(_, value)| text(value))
            .collect()
    }

    /// Whether a filter reads synonyms from a file.
    #[must_use]
    pub fn has_synonyms_file(&self) -> bool {
        let mut keys = self.settings.keys();
        keys.any(|key| key.starts_with("filter.") && key.ends_with(".synonyms_path"))
    }

    /// Whether the filters read their rules from `sets`.
    #[must_use]
    pub fn reads(&self, sets: &Arc<Sets>) -> bool {
        self.sets
            .as_ref()
            .is_some_and(|read| Arc::ptr_eq(read, sets))
    }

    /// Has the filters read their rules from `sets`.
    pub fn read_from(&mut self, sets: &Arc<Sets>) {
        self.sets = Some(Arc::clone(sets));
    }

    /// These with every file as if it were empty.
    pub(super) fn without_files(&self) -> Self {
        Self {
            without_files: true,
            ..self.clone()
        }
    }

    /// The settings of a filter of the type `kind`, with the rules of the synonyms set that `params` name.
    ///
    /// # Errors
    ///
    /// Edgewit's `illegal_argument_exception` for a filter that has rules of its own too, or that is for indexing.
    pub(super) fn with_rules(&self, kind: &str, params: &Params) -> Result<Params, IndexError> {
        let mut params = params.clone();
        if matches!(kind, "synonym" | "synonym_graph") {
            synonyms::fill(self.sets.as_deref(), &mut params)?;
        }
        Ok(params)
    }
}

#[cfg(test)]
mod tests;
