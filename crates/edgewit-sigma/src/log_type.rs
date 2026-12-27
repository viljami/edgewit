//! The kinds of logs that rules are about, and what the fields of each are called in the Elastic Common Schema: the tables
//! of OpenSearch's plugin.

use std::{collections::BTreeMap, sync::LazyLock};

/// The names in the schema by the names in rules.
pub type Fields = BTreeMap<String, String>;

static KNOWN: LazyLock<BTreeMap<String, Fields>> =
    LazyLock::new(|| serde_json::from_str(include_str!("log_types.json")).unwrap_or_default());

/// The fields of the log type `name`, in any case; `None` when there is no such type.
#[must_use]
pub fn fields(name: &str) -> Option<&'static Fields> {
    KNOWN.get(&name.to_lowercase())
}

/// The names of all log types.
pub fn names() -> impl Iterator<Item = &'static str> {
    KNOWN.keys().map(String::as_str)
}

#[cfg(test)]
mod tests;
