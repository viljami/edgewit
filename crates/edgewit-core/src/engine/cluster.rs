//! The engine on a node of a cluster (ADR 0022): it opens only the shards allocated to it, and takes the metadata
//! files the cluster manager publishes.

use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::Path,
};

use super::Engine;
use crate::{catalog::IndexMeta, error::IndexError};

impl Engine {
    /// Makes `shards` (index uuid and shard number) the only ones this node opens and searches, or every shard again
    /// with `None`. A replica of an index with segment replication that is now the primary indexes the writes it held
    /// (ADR 0100).
    pub fn set_local_shards(&self, shards: Option<HashSet<(String, u32)>>) {
        *self
            .local
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = shards;
        self.follow_primaries();
    }

    /// Whether shard `number` of index `uuid` is this node's.
    #[must_use]
    pub fn is_local(&self, uuid: &str, number: u32) -> bool {
        self.local
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_none_or(|local| local.contains(&(uuid.to_owned(), number)))
    }

    /// OpenSearch's `unavailable_shards_exception` when shard `number` of `meta` is not on this node.
    pub(super) fn check_local(&self, meta: &IndexMeta, number: u32) -> Result<(), IndexError> {
        if self.is_local(&meta.uuid, number) {
            Ok(())
        } else {
            Err(IndexError::shard_unavailable(&meta.name, number))
        }
    }

    /// Reads the catalog, the templates, the ISM state and the rollup jobs again from `data_dir`, after the cluster
    /// manager published new files.
    ///
    /// # Errors
    ///
    /// A file cannot be read or parsed; the old metadata stays.
    pub fn reload_metadata(&self) -> io::Result<()> {
        self.catalog.reload()?;
        self.templates.reload();
        self.components.reload();
        self.legacy_templates.reload();
        self.scripts.reload();
        self.search_pipelines.reload();
        self.ism.reload();
        self.rollups.reload()?;
        self.sm.reload()?;
        Ok(())
    }

    /// Closes and removes the shards of the indices with these uuids, deleted by the cluster manager. A uuid that is
    /// not one plain directory name is skipped, so a corrupt or forged cluster state cannot remove a directory
    /// outside `data_dir/indices`.
    pub fn forget_indices(&self, uuids: &[String]) {
        for uuid in uuids {
            let _gate = self.gates.of(uuid);
            self.leave_repositories(uuid, None);
            self.write_shards().retain(|(open, _), _| open != uuid);
            if !crate::name::is_plain_dir(uuid) {
                tracing::warn!("not removing index directory [{uuid}]: not a plain directory name");
                continue;
            }
            let dir = self.indices_dir.join(uuid);
            if let Err(err) = fs::remove_dir_all(&dir)
                && err.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!("cannot remove {}: {err}", dir.display());
            }
        }
    }

    /// The bytes each index takes on this node, by uuid.
    #[must_use]
    pub fn sizes(&self) -> BTreeMap<String, u64> {
        let indices = self.catalog.list().into_iter();
        indices
            .map(|meta| {
                let size = dir_size(&self.indices_dir.join(&meta.uuid));
                (meta.uuid, size)
            })
            .collect()
    }
}

/// The bytes of the files in `dir`, by their ending.
pub(crate) fn file_sizes(dir: &Path) -> BTreeMap<String, u64> {
    let mut sizes = BTreeMap::new();
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    for file in files {
        let path = file.path();
        if let (Some(ending), Ok(meta)) = (path.extension(), file.metadata()) {
            *sizes
                .entry(ending.to_string_lossy().into_owned())
                .or_default() += meta.len();
        }
    }
    sizes
}

/// The bytes of every file under `dir`; what cannot be read counts as nothing.
pub(crate) fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| match entry.metadata() {
                Ok(meta) if meta.is_dir() => dir_size(&entry.path()),
                Ok(meta) => meta.len(),
                Err(_) => 0,
            })
            .sum()
    })
}
