//! What a write does to a document, and what it did, as OpenSearch reports it.

use crate::{error::IndexError, store::StoredDoc};

/// OpenSearch's `result` of a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Created,
    Updated,
    Deleted,
    NotFound,
    Noop,
}

impl Outcome {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
            Self::NotFound => "not_found",
            Self::Noop => "noop",
        }
    }
}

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

/// The result of a write: what happened, the document's version and `seq_no` after it, and how many copies hold it
/// (the primary and the replicas that applied it: `_shards.successful`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub outcome: Outcome,
    pub version: u64,
    pub seq_no: u64,
    pub copies: u64,
}
