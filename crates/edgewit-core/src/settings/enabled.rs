//! Which copies of the index may be put on a node, and which may move only to even out the nodes (ADR 0308): the
//! cluster's settings of these names, for one index.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::IndexError;

pub const ALLOCATION: &str = "index.routing.allocation.enable";
pub const REBALANCE: &str = "index.routing.rebalance.enable";

/// The two settings, as given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enabled {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allocation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebalance: Option<String>,
}

impl Enabled {
    /// Sets `key` to `value`, or back to its default; whether it is one of these.
    pub(super) fn set(&mut self, key: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let (place, options) = match key {
            ALLOCATION => (
                &mut self.allocation,
                ["ALL", "PRIMARIES", "NEW_PRIMARIES", "NONE"],
            ),
            REBALANCE => (
                &mut self.rebalance,
                ["ALL", "PRIMARIES", "REPLICAS", "NONE"],
            ),
            _ => return Ok(false),
        };
        if let Some(value) = value.map(str::to_uppercase)
            && !options.contains(&value.as_str())
        {
            let name = key.trim_start_matches("index.routing.");
            let why = format!("Illegal {name} value [{value}]");
            return Err(IndexError::illegal_argument(why));
        }
        *place = value.map(str::to_owned);
        Ok(true)
    }

    /// Adds what was given to `settings`, an index's under `index`.
    pub(crate) fn render(&self, settings: &mut Value) {
        for (kind, value) in [
            ("allocation", &self.allocation),
            ("rebalance", &self.rebalance),
        ] {
            if let Some(value) = value {
                settings["routing"][kind]["enable"] = value.as_str().into();
            }
        }
    }
}

#[cfg(test)]
mod tests;
