//! The connectors, models, groups and tasks, kept in `<data_dir>/_ml/ml.json` (ADR 0340), replaced atomically on every
//! change and published to the cluster. It holds the credentials of the connectors, so only this process's user may read
//! the directory.

use std::{
    io,
    path::Path,
    sync::{Arc, PoisonError},
};

use axum::{
    http::{Method, StatusCode},
    response::IntoResponse as _,
};
use edgewit_core::{atomic_file, id};
use edgewit_ml::{
    Refusal,
    registry::{At, Registry},
};

use crate::{
    cluster::route::changing, error::OpenSearchError, indices::blocking,
    security::audit::now_millis, state::AppState,
};

/// The file, below `data_dir`.
pub const FILE: &str = "_ml/ml.json";

/// The most bytes that the file has: every call reads it.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// What is stored; nothing without a file.
///
/// # Errors
///
/// The file cannot be read, or holds something else.
pub fn load(data_dir: &Path) -> io::Result<Registry> {
    match atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Registry::default()),
        Err(err) => Err(err),
    }
}

/// What is stored.
///
/// # Errors
///
/// The file cannot be read.
pub(super) async fn read(state: &AppState) -> Result<Registry, OpenSearchError> {
    let node = Arc::clone(&state.node);
    blocking(move || {
        // A task that ends in between would look like one that nobody works on.
        let file = node.ml.file.lock();
        let _file = file.unwrap_or_else(PoisonError::into_inner);
        let mut registry = load(&node.data_dir)?;
        registry.end_lost(&node.id, &node.ml.local.running(), now_millis());
        Ok(registry)
    })
    .await
}

/// [`change`] for work that no request waits for. In a cluster it is made as the cluster manager makes the changes of
/// requests, and published.
///
/// # Errors
///
/// Those of `edit`, or this node is no longer the cluster manager.
pub(super) async fn change_later<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut Registry, At) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let Some(cluster) = &state.cluster else {
        return change(state, edit).await;
    };
    let mut made = None;
    let change = async {
        let done = change(state, edit).await;
        let status = done
            .as_ref()
            .err()
            .map_or(StatusCode::OK, OpenSearchError::status);
        made = Some(done);
        status.into_response()
    };
    let request = (&Method::POST, "/_plugins/_ml/models/_register");
    let published = changing(cluster, &state.engine, &state.node, request, change).await;
    match made {
        Some(Ok(_)) if !published.status().is_success() => {}
        Some(done) => return done,
        None => {}
    }
    let refusal = Refusal::status(503, "the cluster did not take the change");
    Err(refusal.into())
}

/// Applies `edit`, stores what it makes, and answers what it says.
///
/// # Errors
///
/// Those of `edit`, and a 400 when the file gets too large.
pub(super) async fn change<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut Registry, At) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let node = Arc::clone(&state.node);
    let answer = blocking(move || {
        let file = node.ml.file.lock();
        let _file = file.unwrap_or_else(PoisonError::into_inner);
        let mut registry = load(&node.data_dir)?;
        let before = bytes_of(&registry)?;
        registry.end_lost(&node.id, &node.ml.local.running(), now_millis());
        let new_id = || id::generate().map_err(|err| Refusal::status(500, err.to_string()));
        let at = At {
            now: now_millis(),
            node: &node.id,
            new_id: &new_id,
        };
        let answer = edit(&mut registry, at);
        let bytes = bytes_of(&registry)?;
        if answer.is_err() || bytes == before {
            return Ok(answer);
        }
        if bytes.len() > MAX_BYTES.max(before.len()) {
            let reason =
                format!("All connectors and models would have more than {MAX_BYTES} bytes");
            return Ok(Err(Refusal::bad(reason)));
        }
        let (dir, name) = FILE.split_once('/').unwrap_or(("", FILE));
        crate::security::store::write_private(&node.data_dir.join(dir), name, &bytes)?;
        node.ml.local.keep(&registry);
        Ok(answer)
    })
    .await?;
    answer.map_err(OpenSearchError::from)
}

fn bytes_of(registry: &Registry) -> io::Result<Vec<u8>> {
    serde_json::to_vec(registry).map_err(io::Error::other)
}
