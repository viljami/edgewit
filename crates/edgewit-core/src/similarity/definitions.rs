//! The settings under `index.similarity.`, as they were given.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Similarities, define::define};
use crate::error::IndexError;

/// The prefix of these settings.
pub const PREFIX: &str = "index.similarity.";

/// The types of OpenSearch, whose names an index cannot give to a similarity.
const BUILT_IN: [&str; 10] = [
    "classic",
    "BM25",
    "LegacyBM25",
    "boolean",
    "DFR",
    "IB",
    "LMDirichlet",
    "LMJelinekMercer",
    "DFI",
    "scripted",
];

/// The settings by the part of their key after [`PREFIX`], such as `my.k1`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Definitions(BTreeMap<String, String>);

impl Definitions {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Sets the setting `key`, or takes it out for `None`.
    pub fn set(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(value) => _ = self.0.insert(key.to_owned(), value.to_owned()),
            None => _ = self.0.remove(key),
        }
    }

    /// The settings as `GET` shows them: nested by the dots in their keys.
    #[must_use]
    pub fn render(&self) -> Value {
        let settings = self.0.iter();
        crate::template::body::nest(
            &settings
                .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
                .collect(),
        )
    }

    /// The similarities that the settings define.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` and `settings_exception` for one that it refuses, and Edgewit's
    /// `illegal_argument_exception` for one with a script.
    pub fn similarities(&self) -> Result<Similarities, IndexError> {
        let mut named: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
        for (key, value) in &self.0 {
            let (name, setting) = key.split_once('.').ok_or_else(|| {
                IndexError::settings(format!(
                    "Failed to get setting group for [] setting prefix and setting [{key}] because of a missing '.'"
                ))
            })?;
            if BUILT_IN.contains(&name) {
                return Err(IndexError::illegal_argument(format!(
                    "illegal value for [{PREFIX}{name}] cannot redefine built-in similarity"
                )));
            }
            named.entry(name).or_default().insert(setting, value);
        }
        let named = named.into_iter().map(|(name, settings)| {
            let similarity = define(name, settings)?;
            Ok((name.to_owned(), similarity))
        });
        Ok(Similarities(named.collect::<Result<_, IndexError>>()?))
    }
}
