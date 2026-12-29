//! Metadata diffs (ADR 0062): what the cluster manager publishes after a metadata change is only what changed, as
//! OpenSearch publishes cluster state diffs. A metadata file that is JSON travels as a JSON merge patch (RFC 7386) of
//! its previous content, so creating one index sends that index's entry of `catalog.json`, not the whole catalog.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    IndexShards, Metadata, awareness::Awareness, balancing::Balancing, copying::Limits,
    disk::Thresholds, drain::Drains, enable::Enable, filter::Filters, limit::PerNode,
    transient::Transient,
};

/// The first Edgewit version (major, minor) that applies [`MetadataDiff`]: until every member runs it, the manager
/// publishes the whole metadata.
pub const SINCE: (u64, u64) = (3, 23);

/// How one metadata file changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileChange {
    /// The file's new content.
    Whole(String),
    /// A JSON merge patch of the file's JSON content.
    Patch(Value),
    Removed,
}

/// What changed between two [`Metadata`]: the parts left out did not change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataDiff {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, FileChange>,
    /// Indices by uuid: their new shards, or none for a deleted index.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub indices: BTreeMap<String, Option<IndexShards>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<Thresholds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Filters>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awareness: Option<Awareness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable: Option<Enable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_node: Option<PerNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balancing: Option<Balancing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copying: Option<Limits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drains: Option<Drains>,
    /// All the transient settings, when one changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transient: Option<Transient>,
}

impl MetadataDiff {
    /// What turns `old` into `new`. Files whose JSON content is equal count as unchanged, however it is written.
    #[must_use]
    pub fn between(old: &Metadata, new: &Metadata) -> Self {
        let mut files = BTreeMap::new();
        for (name, text) in &new.files {
            if let Some(change) = file_change(old.files.get(name), text) {
                files.insert(name.clone(), change);
            }
        }
        for name in old.files.keys() {
            if !new.files.contains_key(name) {
                files.insert(name.clone(), FileChange::Removed);
            }
        }
        let mut indices: BTreeMap<String, Option<IndexShards>> = new
            .indices
            .iter()
            .filter(|(uuid, shards)| old.indices.get(*uuid) != Some(*shards))
            .map(|(uuid, shards)| (uuid.clone(), Some(shards.clone())))
            .collect();
        for uuid in old.indices.keys() {
            if !new.indices.contains_key(uuid) {
                indices.insert(uuid.clone(), None);
            }
        }
        Self {
            files,
            indices,
            disk: (old.disk != new.disk).then_some(new.disk),
            filters: (old.filters != new.filters).then(|| new.filters.clone()),
            awareness: (old.awareness != new.awareness).then(|| new.awareness.clone()),
            enable: (old.enable != new.enable).then_some(new.enable),
            per_node: (old.per_node != new.per_node).then_some(new.per_node),
            balancing: (old.balancing != new.balancing).then_some(new.balancing),
            copying: (old.copying != new.copying).then_some(new.copying),
            drains: (old.drains != new.drains).then(|| new.drains.clone()),
            transient: (old.transient != new.transient).then(|| new.transient.clone()),
        }
    }

    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Applies the diff to `metadata`. Every node applies it to the same metadata, so all of them end up with the
    /// same.
    pub fn apply(&self, metadata: &mut Metadata) {
        for (name, change) in &self.files {
            match change {
                FileChange::Whole(text) => {
                    metadata.files.insert(name.clone(), text.clone());
                }
                FileChange::Patch(patch) => {
                    let mut value = metadata
                        .files
                        .get(name)
                        .and_then(|text| serde_json::from_str(text).ok())
                        .unwrap_or(Value::Null);
                    merge(&mut value, patch);
                    metadata.files.insert(name.clone(), value.to_string());
                }
                FileChange::Removed => {
                    metadata.files.remove(name);
                }
            }
        }
        for (uuid, shards) in &self.indices {
            match shards {
                Some(shards) => metadata.indices.insert(uuid.clone(), shards.clone()),
                None => metadata.indices.remove(uuid),
            };
        }
        if let Some(disk) = &self.disk {
            metadata.disk = *disk;
        }
        if let Some(filters) = &self.filters {
            metadata.filters = filters.clone();
        }
        if let Some(awareness) = &self.awareness {
            metadata.awareness = awareness.clone();
        }
        if let Some(enable) = self.enable {
            metadata.enable = enable;
        }
        if let Some(per_node) = self.per_node {
            metadata.per_node = per_node;
        }
        if let Some(balancing) = self.balancing {
            metadata.balancing = balancing;
        }
        if let Some(copying) = self.copying {
            metadata.copying = copying;
        }
        if let Some(drains) = &self.drains {
            metadata.drains.clone_from(drains);
        }
        if let Some(transient) = &self.transient {
            metadata.transient.clone_from(transient);
        }
    }
}

/// How a file changes from `old` to `new`, if it does: a merge patch when both are JSON objects and the patch can say
/// it, else the whole new content.
fn file_change(old: Option<&String>, new: &str) -> Option<FileChange> {
    let Some(old) = old else {
        return Some(FileChange::Whole(new.to_owned()));
    };
    if old == new {
        return None;
    }
    let parsed = (
        serde_json::from_str::<Value>(old),
        serde_json::from_str::<Value>(new),
    );
    let (Ok(old), Ok(new)) = parsed else {
        return Some(FileChange::Whole(new.to_owned()));
    };
    if old == new {
        return None;
    }
    match patch(&old, &new) {
        Some(patch) if old.is_object() && new.is_object() => Some(FileChange::Patch(patch)),
        _ => Some(FileChange::Whole(new.to_string())),
    }
}

/// The JSON merge patch that turns `old` into `new`, or none when one cannot: a merge patch cannot set a `null` member.
fn patch(old: &Value, new: &Value) -> Option<Value> {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            let mut patch = Map::new();
            for (key, value) in new {
                match old.get(key) {
                    Some(before) if before == value => {}
                    Some(before) if before.is_object() && value.is_object() => {
                        patch.insert(key.clone(), self::patch(before, value)?);
                    }
                    _ if contains_null(value) => return None,
                    _ => {
                        patch.insert(key.clone(), value.clone());
                    }
                }
            }
            for key in old.keys() {
                if !new.contains_key(key) {
                    patch.insert(key.clone(), Value::Null);
                }
            }
            Some(Value::Object(patch))
        }
        _ if contains_null(new) => None,
        _ => Some(new.clone()),
    }
}

/// Whether a merge patch cannot carry `value` as a member: it is `null`, or an object with a `null` member at any
/// depth, since a patch's `null` removes. Arrays are carried as they are.
fn contains_null(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Object(map) => map.values().any(contains_null),
        _ => false,
    }
}

/// Applies a JSON merge patch (RFC 7386) to `target`.
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        target.clone_from(patch);
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    if let Value::Object(map) = target {
        for (key, value) in patch {
            if value.is_null() {
                map.remove(key);
            } else {
                merge(map.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
    }
}

#[cfg(test)]
mod tests;
