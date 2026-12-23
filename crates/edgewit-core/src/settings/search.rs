//! `index.number_of_search_replicas` (ADR 0144): how many copies of each shard only search.

use super::{IndexSettings, Update, remote_store};
use crate::error::IndexError;

pub(super) const REPLICAS: &str = "index.number_of_search_replicas";

/// The first version whose nodes know search copies.
pub const SINCE: (u64, u64) = (10, 0);

impl Update {
    /// Whether it asks for search copies, which nodes from before [`SINCE`] do not know.
    #[must_use]
    pub fn searches(&self) -> bool {
        self.entries().iter().any(|(key, value)| {
            key == REPLICAS && value.as_deref().is_some_and(|value| value != "0")
        })
    }
}

impl IndexSettings {
    /// How many copies of each shard only search.
    #[must_use]
    pub fn number_of_search_replicas(&self) -> u32 {
        self.search_replicas.unwrap_or(0)
    }

    /// How many copies each shard is to have: its primary, its replicas and those that only search, which are all that a
    /// search-only index has.
    #[must_use]
    pub fn copies(&self) -> u64 {
        let search = u64::from(self.number_of_search_replicas());
        if self.blocks.is_search_only() {
            search
        } else {
            1 + u64::from(self.number_of_replicas) + search
        }
    }

    /// Checks that search copies can read the shards of this index: from its repository.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check_search_replicas(&self) -> Result<(), IndexError> {
        if self.number_of_search_replicas() == 0 || self.remote_store.is_some() {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "To set {REPLICAS}, {} must be set to true",
            remote_store::ENABLED
        )))
    }
}

#[cfg(test)]
mod tests;
