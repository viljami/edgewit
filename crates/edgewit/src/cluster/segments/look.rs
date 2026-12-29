//! A replica that takes its primary's segments looks for a commit by itself, now and then (ADR 0476): the message that
//! told it of one may be lost, or its copy fail, and nothing else would tell it before the next write.

use std::{sync::Arc, time::Duration};

use edgewit_core::engine::Engine;
use futures_util::{StreamExt as _, stream};

use super::{super::Cluster, fetch, is_copying};

/// How often a replica looks for a commit it was not told of, or could not copy.
const LOOK: Duration = Duration::from_secs(10);
/// How many replicas of this node look at once.
const AT_ONCE: usize = 4;

/// Keeps every replica of this node that takes its primary's segments up to date, until the process ends.
pub async fn run(cluster: Arc<Cluster>, engine: Arc<Engine>) {
    let mut tick = tokio::time::interval(LOOK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        // A shard that commits holds its lock, so this may take a while.
        let of = Arc::clone(&engine);
        let followers = tokio::task::spawn_blocking(move || of.followers()).await;
        stream::iter(followers.unwrap_or_default())
            .for_each_concurrent(AT_ONCE, |(uuid, shard)| {
                let (cluster, engine) = (Arc::clone(&cluster), Arc::clone(&engine));
                async move {
                    let looked = tokio::task::spawn_blocking(move || {
                        look(&cluster, &engine, &uuid, shard);
                    });
                    // It cannot fail, only panic; the others look all the same.
                    drop(looked.await);
                }
            })
            .await;
    }
}

/// Copies what this node's replica of shard `shard` of index `uuid` lacks, unless a copy is under way.
fn look(cluster: &Cluster, engine: &Engine, uuid: &str, shard: u32) {
    let state = cluster.state();
    let has_live_primary = state
        .copies(uuid, shard)
        .and_then(|copies| copies.primary.as_ref())
        .is_some_and(|node| state.live.contains(node));
    if !has_live_primary || is_copying(cluster, uuid, shard) {
        return;
    }
    if let Err(err) = fetch(cluster, engine, uuid, shard) {
        tracing::info!("the replica of [{uuid}][{shard}] here is behind its primary: {err}");
    }
}
