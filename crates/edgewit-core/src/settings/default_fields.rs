//! `index.query.default_field`: the fields that `query_string`, `simple_query_string` and `multi_match` search when they
//! name none (ADR 0232).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use serde_json::Value;

use super::IndexSettings;

pub(super) const DEFAULT_FIELD: &str = "index.query.default_field";
/// Every field, which is the default too.
const EVERY: &str = "*";

impl IndexSettings {
    /// The fields to search, with the boosts they are written with; `None` for every field.
    #[must_use]
    pub fn default_fields(&self) -> Option<Vec<String>> {
        let given = self.without_effect.get(DEFAULT_FIELD)?;
        let fields: Vec<String> = match listed(given) {
            Some(fields) => fields,
            None if given.is_empty() => return None,
            None => given
                .split(',')
                .map(|field| field.trim().to_owned())
                .collect(),
        };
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

/// The setting `key` as `GET /{index}/_settings` shows it: a list as it was given.
#[must_use]
pub fn shown(key: &str, value: &str) -> Value {
    match listed(value) {
        Some(fields) if key == DEFAULT_FIELD => fields.into(),
        _ => value.into(),
    }
}

#[cfg(test)]
mod tests;
