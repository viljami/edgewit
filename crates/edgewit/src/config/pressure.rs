//! `indexing_pressure.*` (ADR 0120), named as in OpenSearch.

use serde::Deserialize;

use crate::{memory, pressure};

/// `indexing_pressure.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IndexingPressure {
    pub memory: Memory,
}

/// `indexing_pressure.memory.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Memory {
    /// A percentage of the node's memory or a byte size.
    pub limit: String,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            limit: pressure::DEFAULT.to_owned(),
        }
    }
}

impl IndexingPressure {
    /// The key and reason when a value is refused.
    pub(super) fn check(&self) -> Option<(&'static str, String)> {
        memory::share(&self.memory.limit, 0).is_none().then_some((
            pressure::SETTING,
            "must be a percentage of memory, such as 10%, or a size, such as 64mb".to_owned(),
        ))
    }
}
