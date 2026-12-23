//! Indices searched from a snapshot, without a copy of their own (ADR 0143). A snapshot holds documents, so the first
//! restore of one makes segments of them ([`build`]) and keeps those beside it, under [`DIR`]. A node opens such a
//! shard over the repository ([`directory`]) and keeps the parts it reads in a cache on its disk ([`cache`]).

use std::sync::Arc;

use crate::{remote::Segments, settings::searchable::Searchable, snapshot::store::Store};

pub mod build;
pub mod cache;
pub mod directory;
pub mod place;

/// Where a repository keeps the segments of its snapshots. No snapshot's name starts with `_`.
pub const DIR: &str = "_searchable";

impl Searchable {
    /// The segments of shard `number` in `store`, this index's repository.
    #[must_use]
    pub fn segments(&self, store: Arc<dyn Store>, number: u32) -> Segments {
        let base = format!("{DIR}/{}/{}", self.snapshot_uuid, self.index);
        Segments::new(store, &base, number)
    }
}
