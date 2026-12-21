//! The change feed of an index (ADR 0074), read from each of its shards.

use crate::{
    catalog::IndexMeta,
    changes::{self, Cursor, Page},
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
    /// `cluster_block_exception` during recovery, `index_not_found_exception`, `illegal_argument_exception` for an
    /// alias of several indices or a bad or impossible cursor, `changes_expired_exception` for a position whose
    /// deletes are no longer kept, `unavailable_shards_exception` for a shard this node does not hold, or a failure
    /// reading a shard.
    pub fn changes(
        &self,
        name: &str,
        since: Option<&str>,
        size: usize,
    ) -> Result<(IndexMeta, Page), IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        let meta = self.exact(&self.catalog.single_index(name)?)?;
        let cursor = Cursor::parse(since, meta.settings.number_of_shards)?;
        let mut reads = Vec::with_capacity(cursor.0.len());
        for (number, position) in (0_u32..).zip(&cursor.0) {
            let shard = self.open_shard(&meta, number)?;
            match shard.feed(*position, size)? {
                Feed::Read(read) => reads.push(read),
                Feed::Expired { oldest } => {
                    return Err(IndexError::changes_expired(&meta.name, number, oldest));
                }
                Feed::Past { next } => {
                    return Err(IndexError::illegal_argument(format!(
                        "[since] position [{position}] is past the next _seq_no [{next}] of shard [{number}] of [{}]",
                        meta.name
                    )));
                }
            }
        }
        let page = changes::page(&cursor, reads, size);
        Ok((meta, page))
    }
}
