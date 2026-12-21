//! Who sees the documents a primary writes, with their source before and after: the server's compliance audit log
//! (ADR 0076), as the security plugin's indexing listener sees a primary's writes. A replica's copy of a write is not
//! seen again, and neither is a write that changed nothing.

use std::sync::{Arc, OnceLock};

use super::{Outcome, Written};
use crate::store::StoredDoc;

/// Sees the writes of the indices it watches.
pub trait Watcher: Send + Sync + std::fmt::Debug {
    /// Whether the writes to `index` that run now are seen; asked under the shard lock, so it must be quick.
    fn watches(&self, index: &str) -> bool;

    /// A document written, once it is in the WAL and applied.
    fn written(&self, write: &Write<'_>);
}

/// A document a primary wrote.
#[derive(Debug, Clone, Copy)]
pub struct Write<'a> {
    pub index: &'a str,
    pub shard: u32,
    pub id: &'a str,
    /// The source before the write; `None` when the document did not exist.
    pub before: Option<&'a str>,
    /// The source after the write; `None` for a delete.
    pub after: Option<&'a str>,
    /// `Created`, `Updated` or `Deleted`.
    pub outcome: Outcome,
    pub version: u64,
}

/// The watcher an engine's shards share, set once.
#[derive(Debug, Clone, Default)]
pub struct Watchers(Arc<OnceLock<Arc<dyn Watcher>>>);

impl Watchers {
    /// Makes `watcher` see the writes of every shard of the engine; a second watcher is ignored.
    pub fn set(&self, watcher: Arc<dyn Watcher>) {
        let _ = self.0.set(watcher);
    }
}

/// A shard's index name and its engine's watchers.
#[derive(Debug, Clone)]
pub struct Watch {
    index: String,
    to: Watchers,
}

/// A planned write the watcher wants, before its result is known.
#[derive(Debug)]
pub(super) struct Seen {
    id: String,
    before: Option<String>,
    after: Option<String>,
    outcome: Outcome,
    version: u64,
    seq_no: u64,
}

impl Seen {
    pub(super) fn new(
        id: &str,
        before: Option<&StoredDoc>,
        after: Option<&String>,
        written: &Written,
    ) -> Self {
        Self {
            id: id.to_owned(),
            before: before.map(|doc| doc.source.clone()),
            after: after.cloned(),
            outcome: written.outcome,
            version: written.version,
            seq_no: written.seq_no,
        }
    }
}

impl Watch {
    #[must_use]
    pub fn new(index: &str, to: Watchers) -> Self {
        Self {
            index: index.to_owned(),
            to,
        }
    }

    /// Whether the writes that run now are seen: a collector for them, or `None`.
    pub(super) fn collector(&self) -> Option<Vec<Seen>> {
        let watcher = self.to.0.get()?;
        watcher.watches(&self.index).then(Vec::new)
    }

    /// Shows the watcher each of `seen` whose write succeeded.
    pub(super) fn report(
        &self,
        shard: u32,
        seen: &[Seen],
        results: &[Result<Written, crate::error::IndexError>],
    ) {
        let Some(watcher) = self.to.0.get() else {
            return;
        };
        let succeeded = |seq_no: u64| {
            results
                .iter()
                .any(|result| matches!(result, Ok(written) if written.seq_no == seq_no && written.outcome != Outcome::Noop))
        };
        for seen in seen.iter().filter(|seen| succeeded(seen.seq_no)) {
            watcher.written(&Write {
                index: &self.index,
                shard,
                id: &seen.id,
                before: seen.before.as_deref(),
                after: seen.after.as_deref(),
                outcome: seen.outcome,
                version: seen.version,
            });
        }
    }
}

#[cfg(test)]
mod tests;
