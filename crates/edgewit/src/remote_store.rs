//! Remote-backed storage on this node (ADR 0142): its repositories, and the uploads of the shards it holds.

use std::{sync::Arc, time::Duration};

use axum::http::Method;
use edgewit_core::engine::Engine;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    AppState,
    cluster::{Cluster, search_copies},
    config::{Config, remote_store},
    documented, encryption,
};

pub mod members;
pub mod metadata;
pub mod restore;
pub mod stats;

/// Adds the `_remotestore` endpoints to `router`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(restore::restore)))
        .routes(documented(&[Method::GET], routes!(stats::index)))
        .routes(documented(&[Method::GET], routes!(stats::shard)))
        .routes(documented(&[Method::GET], routes!(metadata::index)))
        .routes(documented(&[Method::GET], routes!(metadata::shard)))
}

/// How often the node looks for primaries to bring back, and for deleted indices to remove.
const SECOND: Duration = Duration::from_secs(1);

/// How often the node looks for commits to upload.
const EVERY: Duration = Duration::from_millis(200);

/// Allows `path.repo`, encrypts what repositories get, opens object store repositories with the environment's credentials, and keeps new indices in
/// the repositories that `node.attr.remote_store.*` name, if any.
///
/// # Errors
///
/// An attribute is missing, or a repository cannot be opened.
pub fn set_up(engine: &Engine, config: &Config) -> Result<(), String> {
    let repositories = engine.repositories();
    repositories.allow(config.path.repo.clone());
    if let Some(vault) = encryption::of_repositories(config)? {
        repositories.encrypt(vault);
    }
    repositories.set_remote(Arc::new(edgewit_objectstore::Remote::from_env()));
    let size = crate::searchable::cache_size(&config.node, &config.data_dir);
    repositories.cache.limit(size);
    if let Err(err) = repositories.cache.clean() {
        tracing::warn!("cannot remove the segments of an unfinished restore: {err}");
    }
    let Some(storage) = remote_store::read(&config.node.attr)? else {
        return Ok(());
    };
    repositories
        .set_system(storage.repositories)
        .map_err(|err| err.reason)?;
    engine.catalog().keep_in(storage.indices);
    Ok(())
}

/// Keeps the remote-backed primaries of this node and their repositories in step, both ways.
pub async fn scheduler(engine: Arc<Engine>, cluster: Option<Arc<Cluster>>) {
    tokio::join!(
        upload(Arc::clone(&engine), cluster.clone()),
        bring_back(Arc::clone(&engine)),
        clear(engine, cluster)
    );
}

/// Removes the indices deleted for good, in a cluster those whose deletion it committed, from their repositories.
async fn clear(engine: Arc<Engine>, cluster: Option<Arc<Cluster>>) {
    let mut tick = tokio::time::interval(SECOND);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let (engine, cluster) = (Arc::clone(&engine), cluster.clone());
        let clear = move || {
            let state = cluster.map(|cluster| cluster.state());
            engine.clear_repositories(|uuid| {
                state
                    .as_ref()
                    .is_none_or(|state| !state.metadata.indices.contains_key(uuid))
            });
        };
        let _ = tokio::task::spawn_blocking(clear).await;
    }
}

/// Uploads the commits of this node's remote-backed primaries, each shard beside the others, and tells the copies that
/// only search.
async fn upload(engine: Arc<Engine>, cluster: Option<Arc<Cluster>>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        for (uuid, shard) in engine.backed_up() {
            let cluster = cluster.clone();
            tokio::task::spawn_blocking(move || match shard.back_up() {
                Ok(true) => {
                    if let Some(cluster) = &cluster {
                        search_copies::uploaded(cluster, &uuid, shard.number());
                    }
                }
                Ok(false) => {}
                Err(err) => tracing::warn!("cannot upload shard [{}]: {err}", shard.number()),
            });
        }
    }
}

/// Brings the primaries this node is to hold and has no files of back from their repositories.
async fn bring_back(engine: Arc<Engine>) {
    let mut tick = tokio::time::interval(SECOND);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if engine.is_recovered() {
            let engine = Arc::clone(&engine);
            let _ = tokio::task::spawn_blocking(move || engine.bring_all_back()).await;
        }
    }
}

/// Commits every shard once serving has stopped, then uploads what is left.
///
/// # Errors
///
/// A shard cannot be committed. A failed upload is only logged: the shard's files are here.
pub fn commit_all(engine: &Engine) -> std::io::Result<()> {
    let committed = engine.commit_all();
    for (_, shard) in engine.backed_up() {
        if let Err(err) = shard.back_up() {
            tracing::warn!("cannot upload shard [{}]: {err}", shard.number());
        }
    }
    committed
}
