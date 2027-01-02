//! The data sources, kept in `<data_dir>/_ql/datasources.json` (ADR 0513), replaced atomically on every change and
//! published to the cluster. It holds their credentials, so only this process's user may read the directory.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, PoisonError},
};

use axum::response::{IntoResponse, Response};
use edgewit_core::atomic_file;
use edgewit_datasource::{Fault, source::Source};
use serde::{Deserialize, Serialize};

use super::refused;
use crate::{
    error::OpenSearchError, indices::blocking, node::Node, security::store::write_private,
};

/// The directory and the file in it, below `data_dir`.
const PLACE: (&str, &str) = ("_ql", "datasources.json");
pub const FILE: &str = "_ql/datasources.json";

/// The most bytes that all sources have together: every query of a name with a dot reads them.
const MAX_BYTES: usize = 1024 * 1024;

/// The data sources by their names.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub sources: BTreeMap<String, Source>,
}

/// What is stored; nothing without a file.
///
/// # Errors
///
/// The file cannot be read, or holds something else.
pub fn load(data_dir: &Path) -> io::Result<Stored> {
    match atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Stored::default()),
        Err(err) => Err(err),
    }
}

/// What is stored.
///
/// # Errors
///
/// The file cannot be read.
pub(super) async fn read(node: &Arc<Node>) -> Result<Stored, OpenSearchError> {
    let node = Arc::clone(node);
    blocking(move || Ok(load(&node.data_dir)?)).await
}

/// Applies `edit`, and stores what it makes.
///
/// # Errors
///
/// Those of `edit`, and a 400 when the file gets too large.
pub(super) async fn change(
    node: &Arc<Node>,
    edit: impl FnOnce(&mut Stored) -> Result<(), Fault> + Send + 'static,
) -> Result<(), Response> {
    let node = Arc::clone(node);
    let changed = blocking(move || {
        let _file = node
            .sources
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut stored = load(&node.data_dir)?;
        if let Err(fault) = edit(&mut stored) {
            return Ok(Err(fault));
        }
        let bytes = serde_json::to_vec(&stored).map_err(io::Error::other)?;
        if bytes.len() > MAX_BYTES {
            let why = format!("All data sources would have more than {MAX_BYTES} bytes");
            return Ok(Err(Fault::bad(why)));
        }
        let (dir, name) = PLACE;
        write_private(&node.data_dir.join(dir), name, &bytes)?;
        Ok(Ok(()))
    });
    let changed = changed.await.map_err(IntoResponse::into_response)?;
    changed.map_err(refused)
}
