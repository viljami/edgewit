//! What a write did to a document, as OpenSearch reports it.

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

/// The result of a write: what happened, the document's version and `seq_no` after it, and how many copies hold it
/// (the primary and the replicas that applied it: `_shards.successful`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub outcome: Outcome,
    pub version: u64,
    pub seq_no: u64,
    /// The shard's primary term (ADR 0105); 0 when nothing was written and there is no document.
    pub primary_term: u64,
    pub copies: u64,
}

impl Written {
    /// Whether nothing was written because there was no document, which a script did not want to make.
    #[must_use]
    pub const fn is_of_nothing(&self) -> bool {
        self.primary_term == 0
    }
}
