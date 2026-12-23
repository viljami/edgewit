//! Moving a single node's indices into a cluster (ADR 0025). A node whose `data_dir` holds indices but no cluster
//! state first copies them into `<data_dir>/import` as a snapshot and removes them, so it joins empty, as every node
//! must. Once it holds the cluster state it restores each index into the cluster, through the manager and the
//! cluster's `_bulk`, as [`crate::restore`] does. `import/plan.json` names the indices still to restore, so a node
//! that stops part way finishes after it starts again. An index whose name the cluster already uses stays in the
//! import, untouched, and is reported.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use edgewit_core::{
    engine::Engine,
    error::IndexError,
    snapshot::{
        self, layout,
        store::{FsStore, sealed::SealedStore},
    },
    vault,
};

use super::route::Context;

/// The import's directory in `data_dir`.
pub const DIR: &str = "import";
/// The import's snapshot name and repository name, as error messages show them.
const SNAPSHOT: &str = "single-node";
const PLAN: &str = "plan.json";

/// Before the node joins: when `data_dir` holds indices and no cluster state, copies every index into the import
/// and removes it. Returns whether an import waits to be restored.
///
/// # Errors
///
/// The indices cannot be recovered, copied or removed.
pub fn prepare(engine: &Engine, data_dir: &Path) -> io::Result<bool> {
    let dir = data_dir.join(DIR);
    if super::has_cluster_files(data_dir) || engine.catalog().count() == 0 {
        return Ok(dir.join(PLAN).is_file());
    }
    engine.recover()?;
    let indices = engine.catalog().list();
    let failed = |err: IndexError| io::Error::other(err.reason);
    let store = store(&dir);
    snapshot::write_primaries(engine, &store, SNAPSHOT, &indices).map_err(failed)?;
    let info = layout::Info {
        snapshot: SNAPSHOT.to_owned(),
        uuid: edgewit_core::id::generate()?,
        indices: indices
            .iter()
            .map(|meta| (meta.name.clone(), layout::Index::of(meta)))
            .collect(),
        include_global_state: false,
        metadata: None,
        start_time_in_millis: 0,
        end_time_in_millis: 0,
        shards_total: 0,
        shards_failed: 0,
        in_progress: false,
        taker: None,
    };
    layout::write_info(&store, &info)?;
    let names: Vec<&String> = info.indices.keys().collect();
    write_plan(&dir, &names)?;
    engine.remove_indices(&indices).map_err(failed)?;
    tracing::info!(
        "data_dir held {} indices of a single node; they are moved into the cluster once this node joins it",
        names.len()
    );
    Ok(true)
}

/// The repository in `dir`, encrypted as the rest of `data_dir` is.
fn store(dir: &Path) -> SealedStore {
    SealedStore::new(Arc::new(FsStore::new(dir)), vault::of(dir))
}

/// After the node joined: restores the import into the cluster, then removes it. Retries until it is done.
pub async fn run(context: Arc<Context>, data_dir: PathBuf) {
    let dir = data_dir.join(DIR);
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if context.cluster.manager().is_none() || !context.cluster.wait_caught_up().await {
            continue;
        }
        let engine = Arc::clone(&context.engine);
        let at = dir.clone();
        match tokio::task::spawn_blocking(move || restore(&engine, &at)).await {
            Ok(Ok(kept)) => {
                if kept.is_empty() {
                    if let Err(err) = std::fs::remove_dir_all(&dir) {
                        tracing::warn!("cannot remove {}: {err}", dir.display());
                    }
                } else {
                    tracing::warn!(
                        "indices {kept:?} were not moved into the cluster: it has indices of these names; they stay \
                         in {}",
                        dir.display()
                    );
                }
                tracing::info!("the single node's indices are in the cluster");
                return;
            }
            Ok(Err(err)) => {
                tracing::warn!(
                    "moving the single node's indices into the cluster: {} (retrying)",
                    err.reason
                );
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        }
    }
}

/// Restores every planned index, taking each off the plan once its documents are in. Returns the names left out
/// because the cluster already had an index of that name when the import began.
fn restore(engine: &Engine, dir: &Path) -> Result<Vec<String>, IndexError> {
    let store = store(dir);
    let info = layout::read_info(&store, DIR, SNAPSHOT)?;
    let mut plan = read_plan(dir)?;
    let started = plan.iter().any(|entry| entry.started);
    for entry in &mut plan {
        entry.kept |= !started && engine.catalog().get(&entry.name).is_some();
        entry.started = true;
    }
    write_entries(dir, &plan)?;
    let kept: Vec<String> = plan
        .iter()
        .filter(|entry| entry.kept)
        .map(|entry| entry.name.clone())
        .collect();
    while let Some(position) = plan.iter().position(|entry| !entry.kept) {
        let name = plan[position].name.clone();
        let body = crate::restore::own_body(&info.indices[&name]);
        crate::restore::restore_index(
            engine,
            &store,
            &info,
            (&name, &name),
            &body,
            &mut Vec::new(),
        )?;
        plan.remove(position);
        write_entries(dir, &plan)?;
    }
    let restored = info.indices.keys().filter(|name| !kept.contains(name));
    let restored = restored.map(|name| (name, name.as_str()));
    crate::restore::adopt_streams(engine, &info, restored, true)?;
    Ok(kept)
}

/// One index of the plan.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Entry {
    name: String,
    /// The cluster had an index of this name when the import began.
    #[serde(default)]
    kept: bool,
    /// The import began: names the cluster has from now on may be this import's own.
    #[serde(default)]
    started: bool,
}

fn write_plan(dir: &Path, names: &[&String]) -> io::Result<()> {
    let entries: Vec<Entry> = names
        .iter()
        .map(|name| Entry {
            name: (*name).clone(),
            kept: false,
            started: false,
        })
        .collect();
    write_entries(dir, &entries)
}

fn write_entries(dir: &Path, entries: &[Entry]) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(entries).map_err(io::Error::other)?;
    edgewit_core::atomic_file::write(dir, PLAN, &bytes)
}

fn read_plan(dir: &Path) -> io::Result<Vec<Entry>> {
    serde_json::from_slice(&edgewit_core::atomic_file::read(&dir.join(PLAN))?)
        .map_err(io::Error::other)
}
