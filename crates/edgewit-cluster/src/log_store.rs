//! The Raft log and vote on disk (ADR 0022): `<dir>/vote.json` and `<dir>/log.json`, each replaced atomically and
//! durably ([`edgewit_core::atomic_file::write`]) before openraft hears that the write is done. Cluster state changes
//! are rare and the log is compacted behind every snapshot, so rewriting the whole file stays small.

use std::{
    collections::BTreeMap,
    fmt::Debug,
    io,
    ops::RangeBounds,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use openraft::{
    LogState, RaftLogReader,
    alias::{LogIdOf, VoteOf},
    entry::RaftEntry,
    storage::{IOFlushed, RaftLogStorage},
};
use serde::{Deserialize, Serialize};

use crate::TypeConfig;

type Entry = <TypeConfig as openraft::RaftTypeConfig>::Entry;
type LogId = LogIdOf<TypeConfig>;
type Vote = VoteOf<TypeConfig>;

const VOTE_FILE: &str = "vote.json";
const LOG_FILE: &str = "log.json";

/// The log file's content.
#[derive(Default, Serialize, Deserialize)]
struct LogFile {
    last_purged: Option<LogId>,
    committed: Option<LogId>,
    entries: Vec<Entry>,
}

#[derive(Debug, Default)]
struct Inner {
    last_purged: Option<LogId>,
    committed: Option<LogId>,
    log: BTreeMap<u64, Entry>,
    vote: Option<Vote>,
}

/// The durable log. Clones share it.
#[derive(Debug, Clone)]
pub struct LogStore {
    dir: PathBuf,
    inner: Arc<Mutex<Inner>>,
}

impl LogStore {
    /// The log in `dir`, created if missing.
    ///
    /// # Errors
    ///
    /// `dir` cannot be created, or a file in it cannot be read or parsed.
    pub fn open(dir: &Path) -> io::Result<Self> {
        edgewit_core::atomic_file::create_dir_all(dir)?;
        let vote = read::<Vote>(&dir.join(VOTE_FILE))?;
        let file = read::<LogFile>(&dir.join(LOG_FILE))?.unwrap_or_default();
        Ok(Self {
            dir: dir.to_owned(),
            inner: Arc::new(Mutex::new(Inner {
                last_purged: file.last_purged,
                committed: file.committed,
                log: file
                    .entries
                    .into_iter()
                    .map(|entry| (entry.index(), entry))
                    .collect(),
                vote,
            })),
        })
    }

    /// Whether this node has never been part of a cluster: no vote and no log.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let inner = self.lock();
        inner.vote.is_none() && inner.log.is_empty() && inner.last_purged.is_none()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn persist(&self, inner: &Inner) -> io::Result<()> {
        let file = LogFile {
            last_purged: inner.last_purged,
            committed: inner.committed,
            entries: inner.log.values().cloned().collect(),
        };
        write(&self.dir, LOG_FILE, &file)
    }
}

impl RaftLogReader<TypeConfig> for LogStore {
    async fn try_get_log_entries<RB: RangeBounds<u64> + Clone + Debug>(
        &mut self,
        range: RB,
    ) -> Result<Vec<Entry>, io::Error> {
        Ok(self
            .lock()
            .log
            .range(range)
            .map(|(_, entry)| entry.clone())
            .collect())
    }

    async fn read_vote(&mut self) -> Result<Option<Vote>, io::Error> {
        Ok(self.lock().vote)
    }
}

impl RaftLogStorage<TypeConfig> for LogStore {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> Result<LogState<TypeConfig>, io::Error> {
        let inner = self.lock();
        let last = inner.log.values().next_back().map(RaftEntry::log_id);
        Ok(LogState {
            last_purged_log_id: inner.last_purged,
            last_log_id: last.or(inner.last_purged),
        })
    }

    async fn save_committed(&mut self, committed: Option<LogId>) -> Result<(), io::Error> {
        let mut inner = self.lock();
        inner.committed = committed;
        self.persist(&inner)
    }

    async fn read_committed(&mut self) -> Result<Option<LogId>, io::Error> {
        Ok(self.lock().committed)
    }

    async fn save_vote(&mut self, vote: &Vote) -> Result<(), io::Error> {
        let mut inner = self.lock();
        write(&self.dir, VOTE_FILE, vote)?;
        inner.vote = Some(*vote);
        Ok(())
    }

    async fn append<I>(
        &mut self,
        entries: I,
        callback: IOFlushed<TypeConfig>,
    ) -> Result<(), io::Error>
    where
        I: IntoIterator<Item = Entry>,
    {
        let mut inner = self.lock();
        for entry in entries {
            inner.log.insert(entry.index(), entry);
        }
        let result = self.persist(&inner);
        let reported = result
            .as_ref()
            .copied()
            .map_err(|err| io::Error::new(err.kind(), err.to_string()));
        callback.io_completed(reported);
        result
    }

    async fn truncate_after(&mut self, last_log_id: Option<LogId>) -> Result<(), io::Error> {
        let mut inner = self.lock();
        let from = last_log_id.map_or(0, |id| id.index() + 1);
        inner.log.retain(|index, _| *index < from);
        self.persist(&inner)
    }

    async fn purge(&mut self, log_id: LogId) -> Result<(), io::Error> {
        let mut inner = self.lock();
        inner.log.retain(|index, _| *index > log_id.index());
        inner.last_purged = Some(log_id);
        self.persist(&inner)
    }

    async fn get_log_reader(&mut self) -> Self::LogReader {
        self.clone()
    }
}

/// `path` parsed, or `None` when it does not exist.
pub(crate) fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<Option<T>> {
    match edgewit_core::atomic_file::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {err}", path.display()),
            )
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Replaces `dir/name` with `value` as JSON, atomically and durably.
pub(crate) fn write<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    edgewit_core::atomic_file::write(dir, name, &bytes)
}

#[cfg(test)]
mod tests;
