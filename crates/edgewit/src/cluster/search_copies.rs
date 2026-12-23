//! The copies on this node that only search (ADR 0144): each follows the commits its primary uploads to the shard's
//! repository. The primary's node tells it of a new one ([`uploaded`]); it also looks by itself, now and then ([`run`]).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use edgewit_cluster::{Command, state::CopyOf};
use edgewit_core::{engine::Engine, remote::Seen};

use super::{
    Cluster,
    replication::{REFRESH, ShardOf, block_on},
};

/// How often a copy without a commit looks for one.
const TICK: Duration = Duration::from_secs(1);
/// How often the others look for a commit they were not told of.
const LOOK: Duration = Duration::from_secs(30);
/// How long a copy may take to download a commit it was told of.
const TIMEOUT: Duration = Duration::from_secs(60);

/// What a copy took last from its repository, and when it looked.
#[derive(Debug, Default)]
struct Last {
    seen: Option<Seen>,
    looked: Option<Instant>,
}

/// A shard, by its index's uuid and its number.
type Shard = (String, u32);

/// The search copies of this node, by index uuid and shard. Each is locked while it copies a commit.
#[derive(Debug, Default)]
pub struct Following(Mutex<HashMap<Shard, Arc<Mutex<Last>>>>);

impl Following {
    fn of(&self, shard: &Shard) -> Arc<Mutex<Last>> {
        Arc::clone(lock(&self.0).entry(shard.clone()).or_default())
    }

    /// Forgets the copies that `held` does not name: one that comes back starts over.
    fn keep(&self, held: impl Fn(&Shard) -> bool) {
        lock(&self.0).retain(|shard, _| held(shard));
    }
}

/// Whether this node's copy of shard `shard` of index `uuid` only searches.
pub fn holds(cluster: &Cluster, uuid: &str, shard: u32) -> bool {
    let state = cluster.state();
    let copies = state.copies(uuid, shard);
    copies.is_some_and(|copies| copies.search.nodes.contains(&cluster.local.id))
}

/// Tells the live search copies of shard `shard` of index `uuid` that its repository has a new commit. Returns at once.
pub fn uploaded(cluster: &Arc<Cluster>, uuid: &str, shard: u32) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let state = cluster.state();
    let Some(copies) = state.copies(uuid, shard) else {
        return;
    };
    let nodes = copies.search.nodes.iter();
    for member in nodes
        .filter(|node| state.live.contains(*node))
        .filter_map(|node| state.members.get(node))
    {
        let (cluster, transport) = (Arc::clone(cluster), member.transport.clone());
        let message = ShardOf {
            uuid: uuid.to_owned(),
            shard,
        };
        runtime.spawn(async move {
            let sent = cluster
                .client
                .post_json::<_, ()>(&transport, REFRESH, &message, TIMEOUT);
            if let Err(err) = sent.await {
                tracing::debug!(
                    "a search copy of [{}][{}] did not take the new commit: {}",
                    message.uuid,
                    message.shard,
                    err.message
                );
            }
        });
    }
}

/// Copies the newest commit in the repository of shard `shard` of index `uuid` to this node's search copy, and has the
/// cluster manager note that a copy that had none answers searches now.
///
/// # Errors
///
/// The repository cannot be read, or the cluster manager did not note it.
pub fn follow(cluster: &Cluster, engine: &Engine, uuid: &str, shard: u32) -> Result<(), String> {
    let last = cluster.following.of(&(uuid.to_owned(), shard));
    let mut last = lock(&last);
    last.looked = Some(Instant::now());
    last.seen = engine
        .mirror((uuid, shard), last.seen)
        .map_err(|err| err.reason)?;
    if last.seen.is_none() {
        return Ok(());
    }
    let state = cluster.state();
    let id = &cluster.local.id;
    let waits = state
        .copies(uuid, shard)
        .filter(|copies| copies.search.nodes.contains(id) && !copies.search.started.contains(id));
    let Some(copies) = waits else {
        return Ok(());
    };
    let started = Command::InSync(CopyOf {
        uuid: uuid.to_owned(),
        shard,
        node: id.clone(),
        term: copies.term,
    });
    block_on(cluster.propose_anywhere(started)).map(drop)
}

/// Keeps every search copy of this node up to date, until the process ends.
pub async fn run(cluster: Arc<Cluster>, engine: Arc<Engine>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let state = cluster.state();
        if cluster.synced() < state.version {
            continue;
        }
        let held = state.search_copies_of(&cluster.local.id);
        cluster.following.keep(|shard| held.contains(shard));
        for shard in held {
            let started = state
                .copies(&shard.0, shard.1)
                .is_some_and(|copies| copies.search.started.contains(&cluster.local.id));
            let last = cluster.following.of(&shard);
            // One that is copying a commit is up to date soon.
            let due = last.try_lock().is_ok_and(|last| {
                last.looked
                    .is_none_or(|looked| !started || looked.elapsed() >= LOOK)
            });
            if !due {
                continue;
            }
            let (cluster, engine) = (Arc::clone(&cluster), Arc::clone(&engine));
            tokio::task::spawn_blocking(move || {
                let (uuid, number) = shard;
                if let Err(reason) = follow(&cluster, &engine, &uuid, number) {
                    tracing::info!("the search copy of [{uuid}][{number}] is behind: {reason}");
                }
            });
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
