//! The change feed of an index (ADR 0074), read from each of its shards.

use crate::{
    catalog::IndexMeta,
    changes::{self, Cursor, MAX_BYTES, Page, Position},
    error::IndexError,
    restrict::{self, Restriction, Restrictions},
    search::among::among,
    shard::Feed,
};

use super::Engine;

impl Engine {
    /// The first `size` changes, or fewer when they are large, of the index `name` (or of an alias's only index) since the cursor `since`, and the
    /// cursor to read from next. `restriction` gives what its reader may read of the index.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::feed_start`], `restriction`, [`Engine::shard_feed`] and [`changes::assemble`].
    pub fn changes(
        &self,
        name: &str,
        since: Option<&str>,
        size: usize,
        restriction: impl Fn(&IndexMeta) -> Result<Option<Restriction>, IndexError>,
    ) -> Result<(IndexMeta, Page), IndexError> {
        let (meta, cursor) = self.feed_start(name, since)?;
        let restriction = restriction(&meta)?;
        let feeds = (0_u32..)
            .zip(&cursor.0)
            .map(|(number, position)| {
                self.shard_feed(&meta, number, (*position, size), restriction.as_ref())
            })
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

    /// The first `size` changes, or fewer when they are large, of shard `number` of `meta` from `position`, read from this node's copy, as a user
    /// with `restriction` may read them (ADR 0171).
    ///
    /// # Errors
    ///
    /// `unavailable_shards_exception` for a shard this node does not hold, a failure reading it, or a document-level
    /// security query that does not run on the index.
    pub fn shard_feed(
        &self,
        meta: &IndexMeta,
        number: u32,
        (position, size): (Position, usize),
        restriction: Option<&Restriction>,
    ) -> Result<Feed, IndexError> {
        let shard = self.open_shard(meta, number)?;
        // The shards of an index share what one read may take.
        let shards = meta.settings.number_of_shards.max(1) as usize;
        let size = (size, MAX_BYTES / shards);
        let Some(restriction) = restriction else {
            return shard.feed(position, size, None);
        };
        let mut feed = match &restriction.query {
            Some(query) => shard.feed(
                position,
                size,
                Some(&|searcher, schema, docs| {
                    among(
                        query,
                        (meta, number),
                        (searcher, schema),
                        docs.iter().copied(),
                    )
                }),
            ),
            None => shard.feed(position, size, None),
        }?;
        // The query reads the fields it names, hidden from the user or not, so only the sources use the rule.
        let restrictions = Restrictions::from([(meta.name.clone(), restriction.clone())]);
        let meta = restrict::restrict_meta(meta.clone(), &restrictions);
        if let Feed::Read(read) = &mut feed {
            for source in read
                .records
                .iter_mut()
                .filter_map(|record| record.source.as_mut())
            {
                *source = String::from_utf8_lossy(&restrict::source(&meta, source.as_bytes()))
                    .into_owned();
            }
        }
        Ok(feed)
    }
}

#[cfg(test)]
mod tests;
