//! The write block of a follower index (ADR 0087).

use super::IndexSettings;
use crate::error::IndexError;

impl IndexSettings {
    /// Refuses a write or delete of documents in the follower index `name` (ADR 0087): only replication writes to it.
    ///
    /// # Errors
    ///
    /// OpenSearch's `cluster_block_exception` (403).
    pub fn followed(&self, name: &str) -> Result<(), IndexError> {
        match self.follower_of {
            Some(_) => Err(IndexError::replication_blocked(name)),
            None => Ok(()),
        }
    }
}
