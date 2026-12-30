//! What the readers of streams keep beside the shards they fill (ADR 0490).

use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, atomic::Ordering},
};

use super::Engine;
use crate::{
    catalog::IndexMeta, error::IndexError, ingestion::Position, settings::ingestion::Start,
    shard::Shard,
};

impl Engine {
    /// Shard `number` of `meta`, for the writes of a stream.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the shard cannot be opened, and `unavailable_shards_exception` when it is not on this node.
    pub fn shard_of(&self, meta: &IndexMeta, number: u32) -> Result<Arc<Shard>, IndexError> {
        self.open_shard(meta, number)
    }

    /// How far shard `number` of `meta` has read its partition; `None` before it began.
    ///
    /// # Errors
    ///
    /// The file that says it cannot be read.
    pub fn position(&self, meta: &IndexMeta, number: u32) -> io::Result<Option<Position>> {
        Position::load(&self.shard_dir(meta, number))
    }

    /// Keeps how far shard `number` of `meta` has read its partition, unless its files are gone.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn keep_position(
        &self,
        meta: &IndexMeta,
        number: u32,
        position: &Position,
    ) -> io::Result<()> {
        let dir = self.shard_dir(meta, number);
        if dir.exists() {
            position.save(&dir)?;
        }
        Ok(())
    }

    /// Has the indices `names` no longer read their streams.
    ///
    /// # Errors
    ///
    /// Those of [`crate::catalog::Catalog::update`].
    pub fn pause_ingestion(&self, names: &[String]) -> Result<(), IndexError> {
        self.catalog.update(names, |meta| {
            meta.ingestion_paused = true;
            Ok(())
        })
    }

    /// Has the indices `names` read on, their shards in `places` from there.
    ///
    /// # Errors
    ///
    /// Those of [`crate::catalog::Catalog::update`].
    pub fn resume_ingestion(
        &self,
        names: &[String],
        places: &BTreeMap<u32, Start>,
    ) -> Result<(), IndexError> {
        self.catalog.update(names, |meta| {
            meta.ingestion_paused = false;
            meta.ingestion_resumed.again(places);
            Ok(())
        })
    }

    /// Says whether every node of the cluster reads streams. One of an earlier version would hold a shard and not fill it.
    pub fn set_reads_streams(&self, all: bool) {
        self.refuses_streams.store(!all, Ordering::Relaxed);
    }

    /// Refuses the new index `meta` when it reads a stream and a node does not.
    pub(super) fn check_ingestion(&self, meta: &IndexMeta) -> Result<(), IndexError> {
        if meta.settings.ingestion.is_on() && self.refuses_streams.load(Ordering::Relaxed) {
            return Err(IndexError::illegal_argument(
                "an index cannot read a stream until every node of the cluster runs a version of Edgewit that does",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
