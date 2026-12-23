//! What deleted indices leave in their repositories (ADR 0142). It goes only once the deletion is certain, away from
//! the request that asked for it, and again when a repository cannot be reached.

use std::sync::{Arc, Mutex, PoisonError};

use super::Engine;
use crate::{catalog::IndexMeta, error::IndexError, shard::Shard};

/// How often a removal is tried before what is left stays in the repository.
const TRIES: u32 = 600;

/// The deleted indices whose files are still to be removed.
#[derive(Debug, Default)]
pub struct Deleted(Mutex<Vec<Index>>);

/// A deleted index: its open primaries here, and on the node that deleted it, its repositories.
#[derive(Debug)]
struct Index {
    uuid: String,
    shards: Vec<Arc<Shard>>,
    repositories: Vec<String>,
    tries: u32,
}

impl Deleted {
    fn add(&self, index: Index) {
        if !index.shards.is_empty() || !index.repositories.is_empty() {
            self.lock().push(index);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Index>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Engine {
    /// Notes that index `uuid` was deleted, before its shards close; with its `meta` on the node that deleted it, which
    /// then removes the shards of every node.
    pub(in crate::engine) fn leave_repositories(&self, uuid: &str, meta: Option<&IndexMeta>) {
        let open = self.read_shards();
        let shards = open
            .iter()
            .filter(|((of, number), shard)| {
                of == uuid && shard.has_backup() && self.is_local(uuid, *number)
            })
            .map(|(_, shard)| Arc::clone(shard))
            .collect();
        drop(open);
        let remote = meta.and_then(|meta| meta.settings.remote_store.as_ref());
        let repositories = remote.map_or_else(Vec::new, |remote| {
            vec![remote.segments.clone(), remote.translog.clone()]
        });
        self.repositories.deleted.add(Index {
            uuid: uuid.to_owned(),
            shards,
            repositories,
            tries: 0,
        });
    }

    /// Removes what the deleted indices that are `gone` for good left in their repositories. One that is not waits, or
    /// is forgotten when it is back because its deletion failed.
    pub fn clear_repositories(&self, gone: impl Fn(&str) -> bool) {
        let deleted = std::mem::take(&mut *self.repositories.deleted.lock());
        if deleted.is_empty() {
            return;
        }
        let indices = self.catalog.list();
        for mut index in deleted {
            if indices.iter().any(|meta| meta.uuid == index.uuid) {
                continue;
            }
            if gone(&index.uuid) {
                let Err(err) = self.clear(&index) else {
                    continue;
                };
                index.tries += 1;
                if index.tries == 1 || index.tries == TRIES {
                    let (uuid, err) = (&index.uuid, err.reason);
                    tracing::warn!(
                        "cannot remove the deleted index {uuid} from its repositories: {err}"
                    );
                }
                if index.tries == TRIES {
                    continue;
                }
            }
            self.repositories.deleted.add(index);
        }
    }

    fn clear(&self, index: &Index) -> Result<(), IndexError> {
        for shard in &index.shards {
            shard.remove_backup()?;
        }
        for name in &index.repositories {
            self.repositories.get(name)?.1.remove_all(&index.uuid)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
