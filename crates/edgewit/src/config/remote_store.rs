//! `node.attr.remote_store.*` (ADR 0142), OpenSearch's attributes for remote-backed storage: the repositories every new
//! index keeps its segments and its write-ahead log in, and what those repositories are.

use std::collections::BTreeMap;

use edgewit_core::{settings::remote_store::RemoteStore, snapshot::Repository};
use serde_json::{Map, Value};

const PREFIX: &str = "remote_store.";

/// The repositories of a node with remote-backed storage.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteStorage {
    pub indices: RemoteStore,
    /// Every repository the attributes name, by name.
    pub repositories: BTreeMap<String, Repository>,
}

/// What the node attributes `attributes` say, or `None` when they name no repository.
///
/// # Errors
///
/// A missing attribute, as OpenSearch names it.
pub fn read(attributes: &BTreeMap<String, String>) -> Result<Option<RemoteStorage>, String> {
    if !attributes.keys().any(|name| name.starts_with(PREFIX)) {
        return Ok(None);
    }
    let get = |name: &str| {
        let name = format!("{PREFIX}{name}");
        let value = attributes.get(&name).filter(|value| !value.is_empty());
        value
            .cloned()
            .ok_or_else(|| format!("the node doesn't have the node attribute [{name}]"))
    };
    let indices = RemoteStore {
        segments: get("segment.repository")?,
        translog: get("translog.repository")?,
    };
    // OpenSearch asks for it too, and writes nothing there unless `cluster.remote_store.state.enabled` is set.
    let state = get("state.repository")?;
    let mut repositories = BTreeMap::new();
    for name in [&indices.segments, &indices.translog, &state] {
        let kind = get(&format!("repository.{name}.type"))?;
        let prefix = format!("{PREFIX}repository.{name}.settings.");
        let settings: Map<String, Value> = attributes
            .iter()
            .filter_map(|(key, value)| Some((key.strip_prefix(&prefix)?, value)))
            .map(|(key, value)| (key.to_owned(), Value::String(value.clone())))
            .collect();
        repositories.insert(name.clone(), Repository { kind, settings });
    }
    Ok(Some(RemoteStorage {
        indices,
        repositories,
    }))
}

#[cfg(test)]
mod tests;
