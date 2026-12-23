//! The index settings that keep a document when a value does not fit the mapping (ADR 0162, ADR 0163).
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/ignore-malformed/>

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::boolean;
use crate::{error::IndexError, mapping::Skips};

/// Whether fields skip values that do not fit them, unless they say otherwise.
const IGNORE_MALFORMED: &str = "index.mapping.ignore_malformed";
/// Whether a field that conflicts with the mapping is left out. OpenSearch does not have it.
const IGNORE_CONFLICTS: &str = "index.mapping.ignore_conflicts";

/// What an index was given; one that is `None` is off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lenient {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_conflicts: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_malformed: Option<bool>,
}

impl Lenient {
    /// What the index leaves out of a document instead of refusing it.
    #[must_use]
    pub fn skips(self) -> Skips {
        Skips {
            malformed: self.ignore_malformed.unwrap_or(false),
            conflicts: self.ignore_conflicts.unwrap_or(false),
        }
    }

    /// Sets `key` to `value`, or back to its default for `None`; `false` when `key` is not one of these.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value that is neither `true` nor `false`.
    pub(super) fn set(&mut self, key: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let flag = match key {
            IGNORE_CONFLICTS => &mut self.ignore_conflicts,
            IGNORE_MALFORMED => &mut self.ignore_malformed,
            _ => return Ok(false),
        };
        *flag = value.map(boolean).transpose()?;
        Ok(true)
    }

    /// Adds those given to the `index` settings a `GET` shows.
    pub fn render(self, settings: &mut Value) {
        for (name, given) in [
            ("ignore_conflicts", self.ignore_conflicts),
            ("ignore_malformed", self.ignore_malformed),
        ] {
            if let Some(ignore) = given {
                settings["mapping"][name] = ignore.to_string().into();
            }
        }
    }
}

/// Whether `key` is one of these settings, which change only while the index is closed.
pub(super) fn has(key: &str) -> bool {
    [IGNORE_CONFLICTS, IGNORE_MALFORMED].contains(&key)
}
