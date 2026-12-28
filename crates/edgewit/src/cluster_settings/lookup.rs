//! Reading the cluster settings by name, for the parts of the node that act on them.

use std::sync::PoisonError;

use serde_json::{Map, Value};

use super::{Store, known::default_of};
use crate::guards::{self, Creation, Guards};

/// The setting that limits the shards of the open indices.
pub(super) const MAX_SHARDS: &str = "cluster.max_shards_per_node";

/// A setting's value as text, as it was set.
pub(super) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Store {
    /// A setting's value as text, the transient one over the persistent one; none when it is not set.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        values.get(name).map(text)
    }

    /// A setting's value as text, or its default.
    #[must_use]
    pub fn value(&self, name: &str) -> String {
        self.get(name)
            .unwrap_or_else(|| default_of(name).to_owned())
    }

    /// Whether the boolean setting `name`, or its default, is `true`.
    #[must_use]
    pub fn is_on(&self, name: &str) -> bool {
        self.get(name)
            .map_or_else(|| default_of(name) == "true", |text| text == "true")
    }

    /// The blocks and guards in effect (ADR 0133).
    #[must_use]
    pub fn guards(&self) -> Guards {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let on = |name| values.get(name).is_some_and(|value| text(value) == "true");
        Guards {
            requires_name: on(guards::REQUIRES_NAME),
            read_only: on(guards::READ_ONLY),
            allow_delete: on(guards::ALLOW_DELETE),
            creation: if on(guards::CREATE_INDEX) {
                Creation::Blocked
            } else {
                Creation::Allowed
            },
        }
    }

    /// `cluster.max_shards_per_node`: how many shard copies the open indices may have for each data node.
    #[must_use]
    pub fn max_shards_per_node(&self) -> u64 {
        self.get(MAX_SHARDS)
            .and_then(|text| text.parse().ok())
            .or_else(|| default_of(MAX_SHARDS).parse().ok())
            .unwrap_or(u64::MAX)
    }

    /// The transient settings, flat.
    #[must_use]
    pub fn transient(&self) -> Map<String, Value> {
        self.values().transient
    }

    /// Puts the transient settings the cluster manager published in effect (ADR 0133).
    pub fn set_transient(&self, transient: &Map<String, Value>) {
        let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        if values.transient != *transient {
            values.transient.clone_from(transient);
            values.take_effect();
        }
    }

    /// Every setting whose name starts with `prefix`, with its value as text, the transient one over the persistent
    /// one.
    #[must_use]
    pub fn starting_with(&self, prefix: &str) -> Vec<(String, String)> {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let mut names: Vec<&String> = values
            .persistent
            .keys()
            .chain(values.transient.keys())
            .filter(|name| name.starts_with(prefix))
            .collect();
        names.sort();
        names.dedup();
        names
            .into_iter()
            .filter_map(|name| values.get(name).map(|value| (name.clone(), text(value))))
            .collect()
    }
}
