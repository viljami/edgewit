//! `indices.requests.cache.size` (ADR 0466), named as in OpenSearch: how much memory the request cache may use.

use edgewit_core::search::repeated::shelf;
use serde::Deserialize;

use crate::memory;

pub(super) const SETTING: &str = "indices.requests.cache.size";

/// `indices.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Indices {
    pub requests: Requests,
}

/// `indices.requests.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Requests {
    pub cache: Cache,
}

/// `indices.requests.cache.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cache {
    /// A percentage of the node's memory or a byte size.
    pub size: String,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            size: "1%".to_owned(),
        }
    }
}

impl Cache {
    /// Gives the cache its size.
    pub fn apply(&self) {
        let total = memory::total().unwrap_or(1 << 30);
        shelf::set_limit(memory::share(&self.size, total).unwrap_or(0));
    }

    /// The key and reason when a value is refused.
    pub(super) fn check(&self) -> Option<(&'static str, String)> {
        memory::share(&self.size, 0).is_none().then_some((
            SETTING,
            "must be a percentage of memory, such as 1%, or a size, such as 16mb".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests;
