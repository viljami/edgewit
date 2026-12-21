//! One batch of writes to a shard, before and while it reaches the WAL.

use std::collections::HashMap;

use crate::{error::IndexError, store::StoredDoc, wal::Record};

/// Decides a write from the document's current state (`None`: absent).
pub type Decide<'a> = Box<dyn FnOnce(Option<&StoredDoc>) -> Result<Change, IndexError> + 'a>;

/// What a write does to the document, decided from its current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Store this source.
    Index(String),
    Delete,
    /// Nothing: `_update` found the document already as asked.
    Noop,
}

/// One write: the document's id, the decision made from its current state, and whether Edgewit generated the id for
/// this write (ADR 0083). A generated id is new, so the write skips looking the id up and deleting an older document.
pub struct Write<'a> {
    pub id: String,
    pub decide: Decide<'a>,
    pub generated: bool,
}

impl<'a> Write<'a> {
    /// A write to an id the client gave.
    #[must_use]
    pub fn new(id: String, decide: Decide<'a>) -> Self {
        Self {
            id,
            decide,
            generated: false,
        }
    }
}

/// The operations of one [`super::Shard::write_all`] call before they reach the WAL.
#[derive(Default)]
pub(super) struct Batch {
    pub records: Vec<Record>,
    /// Whether each record's id was generated, in the order of `records`.
    pub generated: Vec<bool>,
    /// The state each written id is left in; `None` for a delete.
    pub docs: HashMap<String, Option<StoredDoc>>,
    /// The version of each id deleted in this batch.
    pub deleted: HashMap<String, u64>,
    /// The writes the watcher wants, when it wants this batch's.
    pub seen: Option<Vec<super::watch::Seen>>,
}
