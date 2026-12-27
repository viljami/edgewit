//! `index.query.default_field`: the fields that `query_string`, `simple_query_string` and `multi_match` search when they
//! name none (ADR 0237).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use serde_json::Value;

use super::{IndexSettings, sorted};

pub(super) const DEFAULT_FIELD: &str = "index.query.default_field";
/// Every field, which is the default too.
const EVERY: &str = "*";

impl IndexSettings {
    /// The fields to search, with the boosts they are written with; `None` for every field.
    #[must_use]
    pub fn default_fields(&self) -> Option<Vec<String>> {
        let given = self.without_effect.get(DEFAULT_FIELD)?;
        if given.is_empty() {
            return None;
        }
        let fields = items(given);
        (!fields.iter().any(|field| field == EVERY)).then_some(fields)
    }
}

/// The items of a setting that was given as an array, which is kept as its JSON.
fn listed(given: &str) -> Option<Vec<String>> {
    if !given.starts_with('[') {
        return None;
    }
    let items: Vec<Value> = serde_json::from_str(given).ok()?;
    let items = items.into_iter().map(|item| match item {
        Value::String(text) => text,
        other => other.to_string(),
    });
    Some(items.collect())
}

/// The items of a setting that is a list, or a text with commas.
pub(super) fn items(given: &str) -> Vec<String> {
    match listed(given) {
        Some(items) => items,
        None if given.trim().is_empty() => Vec::new(),
        None => given
            .split(',')
            .map(|item| item.trim().to_owned())
            .collect(),
    }
}

/// A list as it was given, and a text as it is.
pub(super) fn as_given(value: &str) -> Value {
    listed(value).map_or_else(|| value.into(), Value::from)
}

/// The setting `key` as `GET /{index}/_settings` shows it: a list as it was given.
#[must_use]
pub fn shown(key: &str, value: &str) -> Value {
    if key == DEFAULT_FIELD || key.starts_with(sorted::PREFIX) || key.starts_with("index.store.") {
        as_given(value)
    } else {
        value.into()
    }
}

#[cfg(test)]
mod tests;
