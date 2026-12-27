//! A snapshot's global state (ADR 0067): the persistent cluster settings, the index and component templates, the
//! ingest pipelines and the synonyms sets, as the files under `data_dir` that hold them. A snapshot keeps a copy of each file; a restore
//! with `include_global_state` puts each one it holds back in place of the current one, as OpenSearch replaces each
//! kind of global metadata a snapshot holds.

use std::{io, path::Path};

use edgewit_core::snapshot::store::Store;
use edgewit_core::{engine::Engine, snapshot::layout};

use crate::node::Node;

/// The files under `data_dir` that hold the global state.
pub const FILES: &[&str] = &[
    "cluster_settings.json",
    "templates.json",
    edgewit_core::template::COMPONENT_FILE,
    edgewit_core::template::legacy::FILE,
    edgewit_core::scripts::FILE,
    edgewit_core::ingest::store::FILE,
    edgewit_core::search_pipeline::store::FILE,
    edgewit_core::synonyms::FILE,
    edgewit_core::vector_models::FILE,
];

/// Copies the global state files under `data_dir` into `snapshot`.
///
/// # Errors
///
/// A file cannot be read or written.
pub fn save(data_dir: &Path, location: &dyn Store, snapshot: &str) -> io::Result<()> {
    for name in FILES {
        match edgewit_core::atomic_file::read(&data_dir.join(name)) {
            Ok(bytes) => layout::write_global(location, snapshot, name, &bytes)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// The global state files `snapshot` holds, by name.
///
/// # Errors
///
/// A file cannot be read, or is not text.
pub fn load(location: &dyn Store, snapshot: &str) -> io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    for name in FILES {
        if let Some(bytes) = layout::read_global(location, snapshot, name)? {
            let text = String::from_utf8(bytes).map_err(io::Error::other)?;
            files.push(((*name).to_owned(), text));
        }
    }
    Ok(files)
}

/// Writes `files` under the node's `data_dir` and reloads what they hold.
///
/// # Errors
///
/// A file cannot be written.
pub fn apply(engine: &Engine, node: &Node, files: &[(String, String)]) -> io::Result<()> {
    for (name, text) in files {
        if FILES.contains(&name.as_str()) {
            edgewit_core::atomic_file::write(&node.data_dir, name, text.as_bytes())?;
        }
    }
    crate::cluster::sync::reload(engine, node);
    Ok(())
}
