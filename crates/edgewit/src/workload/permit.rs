//! A search's place among those that may run at once (`throttling`). A node counts its own searches; one node of the
//! cluster counts those that all nodes share a limit for, the same one for each of those who share.

use std::{sync::Arc, time::Instant};

use edgewit_cluster::Member;
use edgewit_core::murmur::murmur3;
use edgewit_workload::{
    permits::LEASE,
    throttling::{Breach, Throttling},
};
use tokio::task::JoinHandle;

use super::{
    between::{Answer, Ask, ask},
    state::lock,
};
use crate::{cluster::Cluster, node::Node};

/// A place that is given back when it is dropped.
pub(super) struct Permit {
    node: Arc<Node>,
    key: String,
    number: u64,
    counted: Counted,
}

/// Where a search is counted.
enum Counted {
    Here,
    Shared,
    /// On another node, which is told that the search still runs.
    There {
        cluster: Arc<Cluster>,
        owner: Member,
        telling: JoinHandle<()>,
    },
}

/// Counts a search under `key`, first within the limit of this node and then within that of the cluster.
pub(super) async fn take(
    node: &Arc<Node>,
    limits: &Throttling,
    key: String,
) -> Result<Permit, Breach> {
    let counted = |key, number, counted| Permit {
        node: Arc::clone(node),
        key,
        number,
        counted,
    };
    let workload = &node.workload;
    let own = limits.node_limit.unwrap_or(0);
    if let Some(number) = lock(&workload.here).take(&key, own, Instant::now(), None) {
        return Ok(counted(key, number, Counted::Here));
    }
    let limit = limits.shared_limit.filter(|limit| *limit > 0);
    let limit = limit.ok_or(Breach::Full)?;
    let owner = workload.cluster().and_then(|cluster| {
        let owner = owner(&cluster, &key)?;
        (owner.id != cluster.local.id).then_some((cluster, owner))
    });
    let Some((cluster, owner)) = owner else {
        let number = lock(&workload.shared).take(&key, limit, Instant::now(), None);
        let number = number.ok_or(Breach::Full)?;
        return Ok(counted(key, number, Counted::Shared));
    };
    let asked = Ask::Take {
        key: key.clone(),
        limit,
    };
    let Ok(Answer::Taken(number)) = ask(&cluster, &owner, &asked).await else {
        return Err(Breach::Uncounted);
    };
    let number = number.ok_or(Breach::Full)?;
    let telling = tokio::spawn(tell(
        Arc::clone(&cluster),
        owner.clone(),
        (key.clone(), number),
    ));
    let there = Counted::There {
        cluster,
        owner,
        telling,
    };
    Ok(counted(key, number, there))
}

/// The live node that counts what is under `key`: all nodes find the same one.
fn owner(cluster: &Cluster, key: &str) -> Option<Member> {
    let state = cluster.state();
    let rank = |member: &&Member| murmur3(format!("{key}|{}", member.id).as_bytes());
    state.live_members().max_by_key(rank).cloned()
}

/// Tells `owner` again and again that the search still runs.
async fn tell(cluster: Arc<Cluster>, owner: Member, (key, number): (String, u64)) {
    let asked = Ask::Renew { key, number };
    loop {
        tokio::time::sleep(LEASE / 3).await;
        if let Err(error) = ask(&cluster, &owner, &asked).await {
            tracing::debug!("cannot renew a place for a search: {error}");
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let workload = &self.node.workload;
        match &self.counted {
            Counted::Here => lock(&workload.here).give(&self.key, self.number),
            Counted::Shared => lock(&workload.shared).give(&self.key, self.number),
            Counted::There {
                cluster,
                owner,
                telling,
            } => {
                telling.abort();
                let (cluster, owner) = (Arc::clone(cluster), owner.clone());
                let asked = Ask::Give {
                    key: std::mem::take(&mut self.key),
                    number: self.number,
                };
                if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                    runtime.spawn(async move {
                        // Its time runs out when this does not arrive.
                        let _ = ask(&cluster, &owner, &asked).await;
                    });
                }
            }
        }
    }
}
