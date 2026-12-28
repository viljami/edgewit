//! The workflows, kept in `<data_dir>/_flow/flow.json`, replaced atomically on every change and published to the cluster. A
//! template can have credentials, so only this process's user may read the directory.

use std::{io, path::Path, sync::Arc, sync::PoisonError};

use edgewit_core::atomic_file;
use edgewit_flow::{Refusal, registry::Registry};

use crate::{
    cluster::route::changing_state, error::OpenSearchError, indices::blocking, node::Node,
    security::audit::now_millis, state::AppState,
};

/// The file, below `data_dir`.
pub const FILE: &str = "_flow/flow.json";

/// The most bytes that the file has: the whole cluster gets it with every change.
const MAX_BYTES: usize = 10 * 1024 * 1024;

fn load(dir: &Path) -> io::Result<Registry> {
    match atomic_file::read(&dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Registry::default()),
        Err(err) => Err(err),
    }
}

/// What is stored. The cluster manager carries the workflows out and is the one that is asked for them, so those that it does
/// not carry out just now have ended.
fn current(node: &Node) -> io::Result<Registry> {
    let mut registry = load(&node.data_dir)?;
    registry.end_lost(&node.flows.running(), now_millis());
    Ok(registry)
}

/// What is stored.
///
/// # Errors
///
/// The file cannot be read.
pub(super) async fn read(state: &AppState) -> Result<Registry, Refusal> {
    let node = Arc::clone(&state.node);
    let read = blocking(move || {
        let file = node.flows.file.lock();
        let _file = file.unwrap_or_else(PoisonError::into_inner);
        Ok(current(&node)?)
    });
    Ok(read.await?)
}

/// Applies `edit`, stores what it makes and publishes it, and answers what it says.
///
/// # Errors
///
/// Those of `edit`, a 400 when the file gets too large, or this node is no longer the cluster manager.
pub(super) async fn change<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut Registry, i64) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    let node = Arc::clone(&state.node);
    let changed = blocking(move || {
        let file = node.flows.file.lock();
        let _file = file.unwrap_or_else(PoisonError::into_inner);
        let mut registry = current(&node)?;
        let answer = match edit(&mut registry, now_millis()) {
            Ok(answer) => answer,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let bytes = serde_json::to_vec(&registry).map_err(io::Error::other)?;
        if bytes.len() > MAX_BYTES {
            let reason = format!("All workflows would have more than {MAX_BYTES} bytes");
            return Ok(Err(Refusal::bad(reason)));
        }
        let (dir, name) = FILE.split_once('/').unwrap_or(("", FILE));
        crate::security::store::write_private(&node.data_dir.join(dir), name, &bytes)?;
        Ok(Ok(answer))
    });
    // What `edit` refuses changed nothing, so nothing is published for it.
    let mut refusal = None;
    let change = async {
        changed.await?.map_err(|why| {
            let err = OpenSearchError::illegal_argument(why.reason.clone());
            refusal = Some(why);
            err
        })
    };
    let published = changing_state(state, super::PATH, change).await;
    published.map_err(|err| refusal.unwrap_or_else(|| err.into()))
}
