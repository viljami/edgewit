//! `catalog.json`, where the catalog keeps its indices.

use std::{io, path::Path};

use serde::{Deserialize, Serialize};

use super::{IndexMeta, Indices};
use crate::atomic_file;

const CATALOG_FILE: &str = "catalog.json";

/// The on-disk format. Internal: it may change until the catalog is released.
#[derive(Default, Serialize, Deserialize)]
struct CatalogFile {
    indices: Vec<IndexMeta>,
}

/// The indices in the file under `dir`; none when it has no file.
pub(super) fn load(dir: &Path) -> io::Result<Indices> {
    let file: CatalogFile = match atomic_file::read(&dir.join(CATALOG_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => CatalogFile::default(),
        Err(err) => return Err(err),
    };
    Ok(file
        .indices
        .into_iter()
        .map(|meta| (meta.name.clone(), meta))
        .collect())
}

/// Replaces `catalog.json` atomically and durably ([`atomic_file::write`]).
pub(super) fn commit(dir: &Path, indices: &Indices) -> io::Result<()> {
    let file = CatalogFile {
        indices: indices.values().cloned().collect(),
    };
    atomic_file::write(dir, CATALOG_FILE, &serde_json::to_vec(&file)?)
}
