//! The readers of this node: one for each shard here of an index that reads a stream.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::extract::FromRef;
use edgewit_core::engine::Engine;
use serde_json::Value;
use tokio::{sync::Notify, task::JoinHandle};

use super::{
    reader::{Reader, Shared},
    status::{Seen, Status},
};
use crate::{cluster::Cluster, ingest::Ingest, node::Node, state::AppState};

/// How often the node looks which readers it is to have.
const LOOKS: Duration = Duration::from_millis(500);

/// A shard: the uuid of its index, and its number.
type Key = (String, u32);

/// A reader that runs.
#[derive(Debug)]
struct Running {
    status: Arc<Status>,
    task: JoinHandle<()>,
    /// What its index said when it was last told to look: whether it is paused, and how often it was resumed.
    told: (bool, u64),
}

/// The readers of a node.
#[derive(Debug, Default)]
pub struct Readers {
    running: Mutex<BTreeMap<Key, Running>>,
    /// Told when an index may want a reader.
    look: Notify,
}

impl Readers {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<Key, Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state of the reader of shard `number` of the index `uuid`.
    fn status(&self, uuid: &str, number: u32) -> Option<Arc<Status>> {
        let running = self.lock();
        let found = running.get(&(uuid.to_owned(), number))?;
        Some(Arc::clone(&found.status))
    }

    /// Has the node look at once which readers it is to have, and tell them what their indices say.
    pub(super) fn wake(&self) {
        self.look.notify_one();
    }

    /// What the readers of the indices `uuids` are at, by index and shard.
    pub(crate) fn seen(&self, uuids: &[String]) -> Vec<(String, u32, Seen)> {
        let running = self.lock();
        let asked = running.iter().filter(|((uuid, _), _)| uuids.contains(uuid));
        asked
            .map(|((uuid, number), reader)| (uuid.clone(), *number, reader.status.seen()))
            .collect()
    }

    /// The `polling_ingest_stats` of shard `number` of the index `uuid`, if it reads a stream.
    pub(crate) fn stats(&self, uuid: &str, number: u32) -> Option<Value> {
        let status = self.status(uuid, number)?;
        Some(status.stats(edgewit_core::search::now()))
    }

    /// Starts the readers that are wanted and do not run. The others end by themselves.
    fn start(&self, shared: &Shared) {
        let mut running = self.lock();
        running.retain(|_, reader| !reader.task.is_finished());
        for meta in shared.engine.catalog().list() {
            for number in 0..meta.settings.number_of_shards {
                let key = (meta.uuid.clone(), number);
                let told = (meta.ingestion_paused, meta.ingestion_resumed.times);
                if let Some(reader) = running.get_mut(&key) {
                    if std::mem::replace(&mut reader.told, told) != told {
                        reader.status.wake.notify_one();
                    }
                    continue;
                }
                if !shared.wants(&meta, number) {
                    continue;
                }
                let status = Arc::<Status>::default();
                let reader = Reader::new(shared.clone(), meta.clone(), number, Arc::clone(&status));
                let task = tokio::spawn(reader.run());
                running.insert(key, Running { status, task, told });
            }
        }
    }
}

/// Runs the readers of `node`, for as long as the process does: those of its primaries when it is one of a `cluster`.
pub async fn run(engine: Arc<Engine>, node: Arc<Node>, cluster: Option<Arc<Cluster>>) {
    let readers = Arc::clone(&node.ingestion);
    let state = AppState {
        engine: Arc::clone(&engine),
        node: Arc::clone(&node),
        cluster: cluster.clone(),
        contexts: Arc::default(),
        tasks: Arc::new(crate::tasks::Tasks::new(&node.id)),
    };
    let shared = Shared {
        ingest: Ingest::from_ref(&state),
        engine,
        node,
        cluster,
    };
    loop {
        // A node that comes back may hold a primary that another one took over meanwhile.
        let is_current = match &shared.cluster {
            Some(cluster) => cluster.wait_caught_up().await,
            None => true,
        };
        if is_current && shared.engine.is_recovered() {
            readers.start(&shared);
        }
        // That the time passes is what it waits for.
        _ = tokio::time::timeout(LOOKS, readers.look.notified()).await;
    }
}
