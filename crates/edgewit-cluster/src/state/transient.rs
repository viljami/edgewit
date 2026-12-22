//! The transient cluster settings as the cluster manager publishes them (ADR 0133), so they hold on every node and
//! outlive the manager. The persistent ones are in a metadata file.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The transient settings, once a manager published them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transient {
    /// Whether `settings` say what holds: not before every member runs [`super::enable::SINCE`], and until then each
    /// node keeps its own.
    #[serde(default)]
    pub published: bool,
    /// By name, flat.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Value>,
}

impl Transient {
    /// `settings`, published.
    #[must_use]
    pub fn of(settings: Map<String, Value>) -> Self {
        Self {
            published: true,
            settings,
        }
    }

    /// Whether no manager published any.
    #[must_use]
    pub fn is_unpublished(&self) -> bool {
        !self.published
    }
}
