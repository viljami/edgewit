//! Whether the process that takes a snapshot is still there (ADR 0171): this one, an earlier run of this node, or another
//! node of the cluster.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use edgewit_core::{
    engine::Engine,
    snapshot::taker::{Taker, Takers},
};

use crate::{cluster::Cluster, node::Node};

/// How long to wait before a repository that could not be read is tried again.
const RETRY: Duration = Duration::from_secs(60);

/// What this node knows.
#[derive(Clone)]
struct Known {
    node: String,
    started: u64,
    cluster_uuid: String,
    cluster: Option<Arc<Cluster>>,
}

impl std::fmt::Debug for Known {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Known")
            .field("node", &self.node)
            .finish_non_exhaustive()
    }
}

impl Takers for Known {
    fn this(&self) -> Taker {
        let cluster_uuid = self.cluster.as_ref().map_or_else(
            || self.cluster_uuid.clone(),
            |cluster| cluster.state().cluster_uuid.clone(),
        );
        Taker {
            cluster_uuid,
            node: self.node.clone(),
            started: self.started,
        }
    }

    fn is_gone(&self, taker: &Taker) -> bool {
        let this = self.this();
        if taker.cluster_uuid != this.cluster_uuid {
            return false;
        }
        if taker.node == this.node {
            return taker.started != this.started;
        }
        self.cluster
            .as_ref()
            .is_some_and(|cluster| !cluster.state().live.contains(&taker.node))
    }
}

/// Lets the repositories of `engine` name this node as the taker of its snapshots, and tell the ones left running.
pub(crate) fn follow(engine: &Engine, node: &Node, cluster: Option<&Arc<Cluster>>) {
    engine.repositories().set_takers(Arc::new(Known {
        node: node.id.clone(),
        started: node.started,
        cluster_uuid: node.cluster_uuid.clone(),
        cluster: cluster.cloned(),
    }));
}

/// Writes down the end of the snapshots that an earlier run of this node left running, in every repository; one that
/// cannot be reached is tried again until it can.
pub async fn end_own(engine: Arc<Engine>) {
    let mut done = BTreeSet::new();
    loop {
        let (work, mut ended) = (Arc::clone(&engine), std::mem::take(&mut done));
        let pass = tokio::task::spawn_blocking(move || {
            let repositories = work.repositories();
            let names = repositories
                .all()
                .map(|all| all.into_keys().collect::<Vec<_>>());
            let mut whole = names.is_ok();
            for name in names.unwrap_or_default() {
                if ended.contains(&name) {
                    continue;
                }
                match repositories.end_own(&name) {
                    Ok(()) => {
                        ended.insert(name);
                    }
                    Err(err) => {
                        tracing::debug!(
                            "cannot look for snapshots left running in [{name}]: {}",
                            err.reason
                        );
                        whole = false;
                    }
                }
            }
            (ended, whole)
        })
        .await;
        match pass {
            Ok((_, true)) => return,
            Ok((ended, false)) => done = ended,
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        }
        tokio::time::sleep(RETRY).await;
    }
}
