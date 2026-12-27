//! What an index holds, for the conditions of rollovers and ISM policies.

use super::{Engine, SHARDS_DIR, dir_size};
use crate::{catalog::IndexMeta, error::IndexError};

/// What a primary shard holds: its searchable documents, and its size on disk in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    pub docs: u64,
    pub bytes: u64,
}

/// When an index was made, in epoch milliseconds, and what its primary shards hold, by their number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexStats {
    pub created: u64,
    pub shards: Vec<Held>,
}

impl IndexStats {
    #[must_use]
    pub fn docs(&self) -> u64 {
        self.shards.iter().map(|shard| shard.docs).sum()
    }

    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.shards.iter().map(|shard| shard.bytes).sum()
    }

    /// The number and the bytes of the first of the largest shards.
    #[must_use]
    pub fn largest_shard(&self) -> (usize, u64) {
        let bytes = self.shards.iter().map(|shard| shard.bytes).enumerate();
        bytes.fold(
            (0, 0),
            |most, shard| {
                if shard.1 > most.1 { shard } else { most }
            },
        )
    }
}

impl Engine {
    /// What index `name` holds.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception`, or `i_o_exception` when a shard cannot be opened.
    pub fn stats_of(&self, name: &str) -> Result<IndexStats, IndexError> {
        let meta = self
            .catalog
            .get(name)
            .ok_or_else(|| IndexError::not_found(name))?;
        let shards = match self.peers() {
            Some(peers) => peers.stats(&meta)?,
            None => (0..meta.settings.number_of_shards)
                .map(|number| self.held_by(&meta, number))
                .collect::<Result<_, _>>()?,
        };
        Ok(IndexStats {
            created: meta.creation_date,
            shards,
        })
    }

    fn held_by(&self, meta: &IndexMeta, number: u32) -> Result<Held, IndexError> {
        let docs = self.open_shard(meta, number)?.searcher().num_docs();
        let dir = self.shard_dir(meta, number);
        // The other shards lie inside the first one's directory.
        let others = if number == 0 {
            dir_size(&dir.join(SHARDS_DIR))
        } else {
            0
        };
        let bytes = dir_size(&dir).saturating_sub(others);
        Ok(Held { docs, bytes })
    }
}

#[cfg(test)]
mod tests;
