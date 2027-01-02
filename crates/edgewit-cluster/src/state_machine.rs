//! The Raft state machine (ADR 0022): applies [`Command`]s to the [`ClusterState`], keeps it in `<dir>/state.json`
//! after every batch, and publishes each new state on a watch channel that the node syncs its catalog and shards
//! from. A snapshot is the state as JSON.

use std::{
    io::{self, Cursor},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use futures_util::{Stream, TryStreamExt};
use openraft::{
    EntryPayload, OptionalSend, RaftSnapshotBuilder,
    alias::{LogIdOf, SnapshotMetaOf, SnapshotOf, StoredMembershipOf},
    storage::{EntryResponder, RaftStateMachine},
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    Applied, ClusterState, SnapshotData, TypeConfig,
    log_store::{read, write},
};

const STATE_FILE: &str = "state.json";
const SNAPSHOT_FILE: &str = "snapshot.json";

type LogId = LogIdOf<TypeConfig>;
type Membership = StoredMembershipOf<TypeConfig>;
type SnapshotMeta = SnapshotMetaOf<TypeConfig>;

/// What `state.json` holds.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Stored {
    last_applied: Option<LogId>,
    membership: Membership,
    state: ClusterState,
}

/// What `snapshot.json` holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSnapshot {
    meta: SnapshotMeta,
    data: Vec<u8>,
}

#[derive(Debug)]
struct Inner {
    stored: Stored,
    snapshot: Option<StoredSnapshot>,
}

/// How the states came to this node since it started.
#[derive(Debug, Default)]
struct Came {
    whole: AtomicU64,
    changes: AtomicU64,
}

/// The state machine. Clones share it.
#[derive(Debug, Clone)]
pub struct StateMachine {
    dir: PathBuf,
    inner: Arc<Mutex<Inner>>,
    published: Arc<watch::Sender<Arc<ClusterState>>>,
    came: Arc<Came>,
}

impl StateMachine {
    /// The state machine kept in `dir`, with the state it last applied.
    ///
    /// # Errors
    ///
    /// `dir` cannot be created, or a file in it cannot be read or parsed.
    pub fn open(dir: &Path) -> io::Result<Self> {
        edgewit_core::atomic_file::create_dir_all(dir)?;
        let stored = read::<Stored>(&dir.join(STATE_FILE))?.unwrap_or_default();
        let snapshot = read::<StoredSnapshot>(&dir.join(SNAPSHOT_FILE))?;
        let (published, _) = watch::channel(Arc::new(stored.state.clone()));
        Ok(Self {
            dir: dir.to_owned(),
            inner: Arc::new(Mutex::new(Inner { stored, snapshot })),
            published: Arc::new(published),
            came: Arc::default(),
        })
    }

    /// The states as they are applied, starting with the current one.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Arc<ClusterState>> {
        self.published.subscribe()
    }

    /// The state as last applied.
    #[must_use]
    pub fn current(&self) -> Arc<ClusterState> {
        Arc::clone(&self.published.borrow())
    }

    /// How many states came as a whole since the node started, and how many as a change to the one before.
    #[must_use]
    pub fn came(&self) -> (u64, u64) {
        (
            self.came.whole.load(Relaxed),
            self.came.changes.load(Relaxed),
        )
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn publish(&self, state: &ClusterState) {
        self.published.send_replace(Arc::new(state.clone()));
    }
}

impl RaftSnapshotBuilder<TypeConfig> for StateMachine {
    type SnapshotData = SnapshotData;

    async fn build_snapshot(&mut self) -> Result<SnapshotOf<TypeConfig, SnapshotData>, io::Error> {
        let mut inner = self.lock();
        let data = serde_json::to_vec(&inner.stored.state).map_err(io::Error::other)?;
        let meta = SnapshotMeta {
            last_log_id: inner.stored.last_applied,
            last_membership: inner.stored.membership.clone(),
        };
        let snapshot = StoredSnapshot {
            meta: meta.clone(),
            data: data.clone(),
        };
        write(&self.dir, SNAPSHOT_FILE, &snapshot)?;
        inner.snapshot = Some(snapshot);
        Ok(SnapshotOf::<TypeConfig, SnapshotData> {
            meta,
            snapshot: Cursor::new(data),
        })
    }
}

impl RaftStateMachine<TypeConfig> for StateMachine {
    type SnapshotData = SnapshotData;
    type SnapshotBuilder = Self;

    async fn applied_state(&mut self) -> Result<(Option<LogId>, Membership), io::Error> {
        let inner = self.lock();
        Ok((inner.stored.last_applied, inner.stored.membership.clone()))
    }

    async fn apply<Strm>(&mut self, mut entries: Strm) -> Result<(), io::Error>
    where
        Strm: Stream<Item = Result<EntryResponder<TypeConfig>, io::Error>> + Unpin + OptionalSend,
    {
        let mut responders = Vec::new();
        let mut next = self.lock().stored.clone();
        while let Some((entry, responder)) = entries.try_next().await? {
            let version = entry.log_id.index();
            next.last_applied = Some(entry.log_id);
            self.came.changes.fetch_add(1, Relaxed);
            match &entry.payload {
                EntryPayload::Blank => next.state.version = version,
                EntryPayload::Normal(command) => next.state.apply(command, version),
                EntryPayload::Membership(membership) => {
                    next.membership = Membership::new(Some(entry.log_id), membership.clone());
                    next.state.version = version;
                }
            }
            if let Some(responder) = responder {
                responders.push((responder, version));
            }
        }
        write(&self.dir, STATE_FILE, &next)?;
        self.publish(&next.state);
        self.lock().stored = next;
        for (responder, version) in responders {
            responder.send(Applied { version });
        }
        Ok(())
    }

    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.clone()
    }

    async fn install_snapshot(
        &mut self,
        meta: &SnapshotMeta,
        snapshot: SnapshotData,
    ) -> Result<(), io::Error> {
        let data = snapshot.into_inner();
        let state: ClusterState = serde_json::from_slice(&data).map_err(io::Error::other)?;
        let stored = Stored {
            last_applied: meta.last_log_id,
            membership: meta.last_membership.clone(),
            state,
        };
        let snapshot = StoredSnapshot {
            meta: meta.clone(),
            data,
        };
        write(&self.dir, SNAPSHOT_FILE, &snapshot)?;
        write(&self.dir, STATE_FILE, &stored)?;
        self.publish(&stored.state);
        self.came.whole.fetch_add(1, Relaxed);
        let mut inner = self.lock();
        inner.stored = stored;
        inner.snapshot = Some(snapshot);
        Ok(())
    }

    async fn get_current_snapshot(
        &mut self,
    ) -> Result<Option<SnapshotOf<TypeConfig, SnapshotData>>, io::Error> {
        Ok(self
            .lock()
            .snapshot
            .as_ref()
            .map(|stored| SnapshotOf::<TypeConfig, SnapshotData> {
                meta: stored.meta.clone(),
                snapshot: Cursor::new(stored.data.clone()),
            }))
    }
}

#[cfg(test)]
mod tests;
