//! What a repository's settings allow (ADR 0469): whether anything is written into it, how fast its snapshots are
//! written and read, and how large its chunks get. A setting nothing here names is only kept, as OpenSearch does.

use std::{collections::HashMap, sync::Arc, sync::Mutex, sync::PoisonError};

use serde_json::Value;

use super::{Repositories, Repository, repository_error, store::Store, store::paced::Paced};
use crate::{error::IndexError, pace::Pace, setting, units};

/// The settings, as OpenSearch names them.
const READ_ONLY: &str = "readonly";
const SNAPSHOT_RATE: &str = "max_snapshot_bytes_per_sec";
const RESTORE_RATE: &str = "max_restore_bytes_per_sec";
const CHUNK: &str = "chunk_size";

/// Those that take `true` or `false` and change nothing here.
const FLAGS: &[&str] = &["compress", "cache_repository_data", "support_url_repo"];
/// Those of them that OpenSearch reads before it makes the repository.
const EARLY_FLAGS: &[&str] = &[SYSTEM, "remote_store_index_shallow_copy"];
const SYSTEM: &str = "system_repository";

/// How many bytes of snapshots a node writes in a second by default.
const DEFAULT_RATE: u64 = 40 << 20;
/// The least `chunk_size`.
const LEAST_CHUNK: i64 = 5;

/// What the settings of a repository say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    pub read_only: bool,
    /// How many bytes of snapshots a node writes, and reads for restores, in a second; 0 is no limit.
    snapshot_rate: u64,
    restore_rate: u64,
    /// The most bytes a chunk gets.
    chunk: usize,
}

/// The paces of each repository, by its name: one of snapshots and one of restores.
#[derive(Debug, Default)]
pub(super) struct Paces(Mutex<HashMap<String, Arc<[Arc<Pace>; 2]>>>);

impl Paces {
    fn of(&self, repository: &str) -> Arc<[Arc<Pace>; 2]> {
        let mut paces = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(paces.entry(repository.to_owned()).or_default())
    }
}

impl Limits {
    /// Reads the settings of the repository `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a value a setting does not take.
    pub(super) fn of(name: &str, repository: &Repository) -> Result<Self, IndexError> {
        let text = |setting: &str| repository.settings.get(setting).and_then(Value::as_str);
        let flag = |setting: &&str| text(setting).map_or(Ok(false), setting::boolean);
        for setting in EARLY_FLAGS {
            if flag(setting)? && *setting == SYSTEM {
                return Err(repository_error(
                    name,
                    &format!(
                        "setting {SYSTEM} cannot provide system repository setting; this setting is managed by \
                         OpenSearch"
                    ),
                ));
            }
        }
        let read = || {
            for setting in FLAGS {
                flag(setting)?;
            }
            let rate = |setting: &str, default: u64| match text(setting) {
                None => Ok(default),
                Some(text) => units::byte_size(setting, text)
                    .map(|rate| u64::try_from(rate).unwrap_or_default()),
            };
            Ok(Self {
                read_only: flag(&READ_ONLY)?,
                snapshot_rate: rate(SNAPSHOT_RATE, DEFAULT_RATE)?,
                restore_rate: rate(RESTORE_RATE, 0)?,
                chunk: text(CHUNK).map_or(Ok(usize::MAX), chunk)?,
            })
        };
        read().map_err(|cause: IndexError| {
            repository_error(name, "failed to create repository").with_caused_by(cause)
        })
    }
}

/// The value `text` of `chunk_size`.
fn chunk(text: &str) -> Result<usize, IndexError> {
    let bytes = units::byte_size(CHUNK, text)?;
    if bytes < LEAST_CHUNK {
        return Err(IndexError::illegal_argument(format!(
            "failed to parse value [{text}] for setting [{CHUNK}], must be >= [{LEAST_CHUNK}b]"
        )));
    }
    Ok(usize::try_from(bytes).unwrap_or(usize::MAX))
}

impl Repositories {
    /// The store of the repository `name`, to write snapshots into at the pace its settings allow.
    ///
    /// # Errors
    ///
    /// There is no such repository, or it is read-only.
    pub fn for_snapshots(&self, name: &str) -> Result<Arc<dyn Store>, IndexError> {
        let (limits, store) = self.limited(name)?;
        limits.check_writable(name, "create snapshot in a")?;
        let [pace, _] = &*self.paces.of(name);
        let paced = Paced::writes(store, Arc::clone(pace), limits.snapshot_rate);
        Ok(Arc::new(paced.with_chunks_of(limits.chunk)))
    }

    /// The store of the repository `name`, to restore snapshots from at the pace its settings allow.
    ///
    /// # Errors
    ///
    /// There is no such repository.
    pub fn for_restores(&self, name: &str) -> Result<Arc<dyn Store>, IndexError> {
        let (limits, store) = self.limited(name)?;
        let [_, pace] = &*self.paces.of(name);
        Ok(Arc::new(Paced::reads(
            store,
            Arc::clone(pace),
            limits.restore_rate,
        )))
    }

    /// Refuses to `act`, such as `run cleanup on`, when the repository `name` is read-only.
    ///
    /// # Errors
    ///
    /// OpenSearch's `repository_exception`, or there is no such repository.
    pub fn check_writable(&self, name: &str, act: &str) -> Result<(), IndexError> {
        self.limited(name)?.0.check_writable(name, act)
    }

    /// Whether nothing may be written into the repository `name`.
    ///
    /// # Errors
    ///
    /// There is no such repository.
    pub fn is_read_only(&self, name: &str) -> Result<bool, IndexError> {
        Ok(self.limited(name)?.0.read_only)
    }

    fn limited(&self, name: &str) -> Result<(Limits, Arc<dyn Store>), IndexError> {
        let (repository, store) = self.get(name)?;
        Ok((Limits::of(name, &repository)?, store))
    }
}

impl Limits {
    fn check_writable(&self, name: &str, act: &str) -> Result<(), IndexError> {
        if self.read_only {
            return Err(repository_error(
                name,
                &format!("cannot {act} readonly repository"),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
