//! The change feed of an index (ADR 0074), read from each of its shards.

use crate::{
    catalog::IndexMeta,
    changes::{self, Cursor, Page, Position},
    error::IndexError,
    shard::Feed,
};

use super::Engine;

impl Engine {
    /// The first `size` changes of the index `name` (or of an alias's only index) since the cursor `since`, and the
    /// cursor to read from next.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::feed_start`], [`Engine::shard_feed`] and [`changes::assemble`].
    pub fn changes(
        &self,
        name: &str,
        since: Option<&str>,
        size: usize,
    ) -> Result<(IndexMeta, Page), IndexError> {
        let (meta, cursor) = self.feed_start(name, since)?;
        let feeds = (0_u32..)
            .zip(&cursor.0)
            .map(|(number, position)| self.shard_feed(&meta, number, *position, size))
            .collect::<Result<Vec<_>, _>>()?;
        let page = changes::assemble(&meta.name, &cursor, feeds, size)?;
        Ok((meta, page))
    }

    /// The index a feed read of `name` (or of an alias's only index) reads, and the cursor `since` for it.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` during recovery, `index_not_found_exception`, `illegal_argument_exception` for an
    /// alias of several indices or a bad cursor.
    pub fn feed_start(
        &self,
        name: &str,
        since: Option<&str>,
    ) -> Result<(IndexMeta, Cursor), IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        let meta = self.exact(&self.catalog.single_index(name)?)?;
        let cursor = Cursor::parse(since, meta.settings.number_of_shards)?;
        Ok((meta, cursor))
    }

    /// The first `size` changes of shard `number` of `meta` from `position`, read from this node's copy.
    ///
    /// # Errors
    ///
    /// `unavailable_shards_exception` for a shard this node does not hold, or a failure reading it.
    pub fn shard_feed(
        &self,
        meta: &IndexMeta,
        number: u32,
        position: Position,
        size: usize,
    ) -> Result<Feed, IndexError> {
        Ok(self.open_shard(meta, number)?.feed(position, size)?)
    }
}
