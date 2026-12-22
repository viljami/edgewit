//! The index settings that limit how large one query may be: its values and its regular expressions (ADR 0106).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::at_least;
use crate::error::IndexError;

/// The most values one `terms` query may have.
const MAX_TERMS_COUNT: &str = "index.max_terms_count";
/// The longest regular expression a query may have, in characters.
const MAX_REGEX_LENGTH: &str = "index.max_regex_length";

/// The limits an index was given; one that is `None` has OpenSearch's default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_terms_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_regex_length: Option<u32>,
}

impl Limits {
    /// The most values one `terms` query may have.
    #[must_use]
    pub fn max_terms(&self) -> usize {
        size(self.max_terms_count.unwrap_or(65_536))
    }

    /// The longest regular expression a query may have.
    #[must_use]
    pub fn max_regex(&self) -> usize {
        size(self.max_regex_length.unwrap_or(1000))
    }

    /// Sets the limit `key` to `value`, or back to its default for `None`; `false` when `key` is not a limit.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value that is not a whole number in the setting's range.
    pub(super) fn set(&mut self, key: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let limit = match key {
            MAX_TERMS_COUNT => &mut self.max_terms_count,
            MAX_REGEX_LENGTH => &mut self.max_regex_length,
            _ => return Ok(false),
        };
        *limit = value.map(|value| at_least(key, value, 1)).transpose()?;
        Ok(true)
    }

    /// Adds the limits the index was given to its `settings.index`, as `GET` shows them.
    pub(crate) fn render(&self, settings: &mut Value) {
        for (name, limit) in [
            ("max_terms_count", self.max_terms_count),
            ("max_regex_length", self.max_regex_length),
        ] {
            if let Some(limit) = limit {
                settings[name] = limit.to_string().into();
            }
        }
    }
}

fn size(limit: u32) -> usize {
    usize::try_from(limit).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
