//! A restore gives back all it was asked for, or nothing (ADR 0171).

use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    snapshot::{
        layout::{self, Info},
        store::Store,
    },
};

/// Refuses the index `source` of the snapshot `info` when a shard of it is missing, as OpenSearch does without
/// `partial`. Returns how many are missing with it.
///
/// # Errors
///
/// A shard is missing.
pub(super) fn missing(
    location: &dyn Store,
    (repository, info): (&str, &Info),
    source: &str,
    partial: bool,
) -> Result<u64, IndexError> {
    let shards = info.indices[source].shards;
    let missing = layout::missing_shards(location, &info.snapshot, source, shards);
    if missing.is_empty() || partial {
        return Ok(u64::try_from(missing.len()).unwrap_or(u64::MAX));
    }
    Err(refused(
        repository,
        info,
        &format!("index [{source}] wasn't fully snapshotted - cannot restore"),
    ))
}

/// `snapshot_restore_exception` for the snapshot `info` of `repository`.
pub(super) fn refused(repository: &str, info: &Info, why: &str) -> IndexError {
    IndexError::of(
        ErrorKind::SnapshotRestoreException,
        format!("[{repository}:{}/{}] {why}", info.snapshot, info.uuid),
    )
}

/// Deletes the indices `created` by a restore that failed: they hold a part of their documents.
pub(super) fn undo(engine: &Engine, created: &[String]) {
    for name in created {
        if let Err(kept) = crate::resize::delete(engine, name) {
            tracing::warn!(
                "[{name}], a part of a failed restore, stays: {}",
                kept.reason
            );
        }
    }
}
