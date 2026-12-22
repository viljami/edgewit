//! `cluster.max_shards_per_node` (ADR 0133): how many shard copies the open indices may have together. Checked on
//! every change of the catalog, so creating, opening and restoring an index, a rollover and more replicas all count.

use std::sync::{PoisonError, RwLock};

use super::Indices;
use crate::error::{ErrorKind, IndexError};

/// How many shard copies the open indices may have now.
type Most = Box<dyn Fn() -> u64 + Send + Sync>;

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
        let Some(most) = limit.as_ref().map(|most| most()) else {
            return Ok(());
        };
        if after <= most {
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

/// The shard copies of the open indices: the primaries and the replicas, allocated or not.
fn open_shards(indices: &Indices) -> u64 {
    indices
        .values()
        .filter(|meta| !meta.closed)
        .map(|meta| {
            u64::from(meta.settings.number_of_shards)
                .saturating_mul(1 + u64::from(meta.settings.number_of_replicas))
        })
        .fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests;
