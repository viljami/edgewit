//! A primary that ends ahead of its replicas (ADR 0194). It writes each record down before it sends it, so one that is
//! killed in between, or that can reach neither a replica nor the cluster manager, holds writes that nobody
//! acknowledged and that its in-sync replicas lack. The next write would show the gap, but there may be none. So a
//! primary compares where it and its in-sync replicas end: once after its process started or it took over, and again
//! after a write it could not finish. A replica that ends elsewhere is marked stale and caught up as any other.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use edgewit_core::{engine::Engine, error::IndexError};

use super::{super::Cluster, REPLICATE, Records, WRITE_TIMEOUT, block_on, mark_stale, not_primary};

/// The primary term in which this node's primaries last ended where their in-sync replicas do, by index uuid and
/// shard. A write that every copy takes keeps it so.
#[derive(Debug, Default)]
pub struct Compared(Mutex<HashMap<(String, u32), u64>>);

impl Compared {
    /// Whether the primary was compared in `term`.
    pub(super) fn holds(&self, uuid: &str, shard: u32, term: u64) -> bool {
        self.terms().get(&(uuid.to_owned(), shard)) == Some(&term)
    }

    fn keep(&self, uuid: &str, shard: u32, term: u64) {
        self.terms().insert((uuid.to_owned(), shard), term);
    }

    /// The primary has a write that some replica may lack: it is to be compared again.
    pub(super) fn forget(&self, uuid: &str, shard: u32) {
        self.terms().remove(&(uuid.to_owned(), shard));
    }

    fn terms(&self) -> std::sync::MutexGuard<'_, HashMap<(String, u32), u64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Asks each in-sync replica of this node's primary of shard `shard` of `uuid` where it ends, while no write reaches the
/// shard, and marks those stale that end elsewhere than the primary or do not answer.
///
/// # Errors
///
/// This node does not hold the primary, or a replica could not be marked stale. The primary is then compared again.
pub(super) fn compare(
    cluster: &Arc<Cluster>,
    engine: &Engine,
    uuid: &str,
    shard: u32,
) -> Result<(), IndexError> {
    engine.with_end(uuid, shard, |end| {
        let state = cluster.state();
        let copies = state
            .copies(uuid, shard)
            .filter(|copies| copies.primary.as_deref() == Some(cluster.local.id.as_str()))
            .ok_or_else(|| not_primary(uuid, shard))?;
        let ask = Records {
            uuid: uuid.to_owned(),
            shard,
            term: copies.term,
            primary: cluster.local.id.clone(),
            state_version: cluster.synced(),
            records: Vec::new(),
            next_seq_no: None,
            repair: None,
            waits: false,
            again: false,
        };
        let live = |node: &&String| copies.replicas.contains(node) && state.live.contains(*node);
        for node in copies.in_sync.iter().filter(live) {
            let Some(member) = state.members.get(node) else {
                continue;
            };
            let asked = cluster.client.post_json::<_, u64>(
                &member.transport,
                REPLICATE,
                &ask,
                WRITE_TIMEOUT,
            );
            let asked = cluster.unless_cut_off(cluster.unless_gone(node, asked));
            // An empty shard has nothing a replica could lack.
            let held = if end == 0 { Ok(0) } else { block_on(asked) };
            if held.as_ref().is_ok_and(|held| *held == end) {
                continue;
            }
            tracing::warn!(
                "the primary of [{uuid}][{shard}] ends at {end}, its replica on [{node}] at {held:?}"
            );
            mark_stale(cluster, copies, uuid, shard, node)?;
        }
        cluster.compared.keep(uuid, shard, copies.term);
        Ok(())
    })
}

#[cfg(test)]
mod tests;
