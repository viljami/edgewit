//! The cluster manager notes when an index has moved to another tier (ADR 0517): `index.tiering.state` is then the tier.
//! It is found from the state alone, so the next manager carries on.

use std::{sync::Arc, time::Duration};

use edgewit_cluster::ClusterState;
use edgewit_core::catalog::IndexMeta;

use super::{route::Context, sync};
use crate::{indices::blocking, tiers};

/// How often the manager looks.
const TICK: Duration = Duration::from_secs(1);

/// The names of those of `indices` that are on their way and have nothing left to move in `state`.
fn arrived(indices: Vec<IndexMeta>, state: &ClusterState) -> Vec<String> {
    let is_there = |meta: &IndexMeta| {
        let known = state.metadata.indices.get(&meta.uuid);
        meta.settings.tier().is_moving()
            && known.is_some_and(|known| known.tier == tiers::of(&meta.settings))
            && state
                .tiering(&meta.uuid)
                .is_some_and(|progress| progress.is_done)
    };
    let there = indices.into_iter().filter(is_there);
    there.map(|meta| meta.name).collect()
}

/// Looks whenever this node is the manager, until the process ends.
pub async fn run(context: Arc<Context>) {
    loop {
        tokio::time::sleep(TICK).await;
        if context.cluster.is_leader()
            && let Err(err) = step(&context).await
        {
            tracing::debug!("noting that an index is on its tier: {err}");
        }
    }
}

async fn step(context: &Context) -> Result<(), String> {
    let (cluster, catalog) = (&context.cluster, context.engine.catalog());
    if arrived(catalog.list(), &cluster.state()).is_empty() {
        return Ok(());
    }
    let _metadata = cluster.lock_metadata().await;
    let names = arrived(catalog.list(), &cluster.state());
    let noted = Arc::clone(catalog);
    blocking(move || {
        noted.update(&names, |meta| {
            meta.settings.arrive();
            Ok(())
        })
    })
    .await
    .map_err(|err| format!("{err:?}"))?;
    sync::publish(cluster, &context.engine, &context.node)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests;
