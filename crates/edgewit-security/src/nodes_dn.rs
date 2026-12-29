//! The nodes that may join a cluster, by the names in their certificates (ADR 0474): entries with a name of their own, as
//! `nodes_dn.yml` and `api/nodesdn` hold them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    files::{LoadError, entries},
    pattern::Pattern,
};

/// The file in `security.config_dir`, and its `_meta.type`.
pub const FILE: &str = "nodes_dn.yml";
const META_TYPE: &str = "nodesdn";

/// One entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Entry {
    /// Names, or patterns of them: `CN=*.example.com`.
    pub nodes_dn: Vec<String>,
}

/// The entries by their names.
pub type NodesDn = BTreeMap<String, Entry>;

/// Patterns of names in certificates. Case makes no difference.
#[derive(Debug, Clone, Default)]
pub struct Names(Vec<Pattern>);

impl Names {
    #[must_use]
    pub fn new<'a>(patterns: impl IntoIterator<Item = &'a String>) -> Self {
        let read = |text: &String| Pattern::without_case(text);
        Self(patterns.into_iter().map(read).collect())
    }

    /// Whether `subject`, the name in a certificate, matches as it is or without its spaces.
    #[must_use]
    pub fn has(&self, subject: &str) -> bool {
        let subject = subject.to_lowercase();
        let close = subject.replace(' ', "");
        self.0
            .iter()
            .any(|pattern| pattern.matches(&subject) || pattern.matches(&close))
    }
}

/// Parses `nodes_dn.yml`.
///
/// # Errors
///
/// Text that is not YAML, a missing or wrong `_meta`, or an entry with an unknown or mistyped field.
pub fn parse(text: &str) -> Result<NodesDn, LoadError> {
    entries(FILE, META_TYPE, META_TYPE, text)
}

/// Reads the entries from JSON, as the stored file holds them.
///
/// # Errors
///
/// An unknown field, or a field of the wrong type.
pub fn from_value(value: Value) -> Result<NodesDn, String> {
    serde_json::from_value(value).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
