//! `cluster.max_shards_per_node` (ADR 0133): how many shard copies the open indices may have together. Checked on
//! every change of the catalog, so creating, opening and restoring an index, a rollover and more replicas all count.

use std::sync::{PoisonError, RwLock};

use super::Indices;
use crate::{
    catalog::IndexMeta,
    data_stream,
    error::{ErrorKind, IndexError},
};

/// What the cluster settings allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allowed {
    /// How many shard copies the open indices may have together.
    pub copies: u64,
    /// Whether an index whose name starts with a dot may be created past that (`cluster.ignore_dot_indexes`), but for
    /// those of a data stream.
    pub ignores_dots: bool,
}

/// What is allowed now.
type Most = Box<dyn Fn() -> Allowed + Send + Sync>;

/// The limit; none until it is set.
#[derive(Default)]
pub(super) struct Limit(RwLock<Option<Most>>);

impl std::fmt::Debug for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Limit")
    }
}

impl Limit {
    pub(super) fn set(&self, most: Most) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(most);
    }

    /// Refuses to turn `indices` into `next` when that adds shard copies and then has more than the limit.
    ///
    /// # Errors
    ///
    /// OpenSearch's `validation_exception` (400).
    pub(super) fn check(&self, indices: &Indices, next: &Indices) -> Result<(), IndexError> {
        let (before, after) = (open_shards(indices), open_shards(next));
        if after <= before {
            return Ok(());
        }
        let limit = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let Some(allowed) = limit.as_ref().map(|most| most()) else {
            return Ok(());
        };
        let most = allowed.copies;
        let ignored = |(name, _): &(&String, &IndexMeta)| {
            allowed.ignores_dots
                && name.starts_with('.')
                && !name.starts_with(data_stream::PREFIX)
                && indices.get(*name).is_none_or(|meta| meta.closed)
        };
        let after = after
            - next
                .iter()
                .filter(ignored)
                .map(|(_, meta)| copies(meta))
                .sum::<u64>();
        if after <= most.max(before) {
            return Ok(());
        }
        Err(IndexError::of(
            ErrorKind::ValidationException,
            format!(
                "Validation Failed: 1: this action would add [{}] total LOCAL_ONLY shards, but this cluster currently \
                 has [{before}]/[{most}] maximum LOCAL_ONLY shards open;",
                after - before
            ),
        ))
    }
}

/// The shard copies of the open indices: the primaries, the replicas and those that only search, allocated or not.
fn open_shards(indices: &Indices) -> u64 {
    indices.values().map(copies).fold(0, u64::saturating_add)
}

/// The shard copies of an index, none while it is closed.
fn copies(meta: &IndexMeta) -> u64 {
    if meta.closed {
        return 0;
    }
    u64::from(meta.settings.number_of_shards).saturating_mul(meta.settings.copies())
}

#[cfg(test)]
mod tests;
