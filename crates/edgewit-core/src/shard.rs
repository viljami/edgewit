//! The documents of one index (ADR 0006): its tantivy [`Store`], its [`Wal`], and the live map that makes GET
//! real-time between commits.
//!
//! A write holds the shard lock from reading the current version to applying the change, so writes to one index are
//! serialized and each takes the next `_seq_no`. It is acknowledged only after its WAL record is fsynced (D1).
//! Searches read the last commit through a [`View`] and never take that lock.

mod batch;
pub mod counters;
mod feed;
mod get;
mod history;
mod lost;
pub mod maintenance;
mod outcome;
mod reading;
pub mod remote;
mod repair;
pub mod replica;
mod segments;
mod term;
pub mod watch;

pub use batch::{Change, Decide, Write};
pub use feed::Feed;
pub use history::{FILE as HISTORY_FILE, Start};
pub use outcome::{Outcome, Written};
pub use repair::{Checkpoint, Repair, Source};
pub use term::{PrimaryTerms, Terms};

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use batch::Batch;

use crate::{
    error::IndexError,
    fields,
    mapping::Mappings,
    store::{Store, StoredDoc, View},
    wal::{Op, Record, Wal},
};

/// The WAL's directory inside a shard's directory.
pub const WAL_DIR: &str = "wal";

/// How long a delete is remembered for versioning: OpenSearch's `index.gc_deletes` default.
const GC_DELETES: Duration = Duration::from_secs(60);

/// A WAL this large commits even when `refresh_interval` is `-1`, so replay time and the live map stay bounded.
const MAX_WAL_BYTES: u64 = 64 << 20;

#[derive(Debug)]
pub struct Shard {
    inner: Mutex<Inner>,
    /// What searches read, outside the lock.
    view: View,
    /// The index's mappings as they are now, outside the lock too: every search brings them ([`Shard::use_mappings`]).
    mappings: Mutex<Arc<Mappings>>,
    /// What `_stats` reports (T-154).
    pub counters: counters::Counters,
    /// The shard's number in its index, from 0 (ADR 0019).
    number: u32,
    dir: PathBuf,
    /// In a cluster, where the writes go besides this copy (ADR 0022).
    replication: Option<replica::Replication>,
    /// Held from a replicated write to its last replica, so the replicas get the writes in `_seq_no` order.
    order: Mutex<()>,
    /// Who sees this primary's writes (ADR 0076).
    watch: Option<watch::Watch>,
    /// Whom to ask for its primary term (ADR 0105).
    term: term::Term,
    /// Where a remote-backed index's primary uploads to (ADR 0142).
    remote: Option<remote::Backup>,
    /// The bytes of the segments it reads from a snapshot's repository (ADR 0143).
    elsewhere: u64,
}

#[derive(Debug)]
struct Inner {
    /// The mappings new writes are indexed with: the shard's when the lock was taken.
    mappings: Arc<Mappings>,
    store: Store,
    wal: Wal,
    /// Every document written since the last commit; `None` for a delete.
    live: HashMap<String, Option<StoredDoc>>,
    /// Deleted ids and their version at deletion, kept for [`GC_DELETES`].
    tombstones: HashMap<String, (u64, Instant)>,
    next_seq_no: u64,
    last_refresh: Instant,
    /// The deletes kept to catch up a replica, and the term of the documents (ADR 0052).
    history: history::History,
    /// A replica of an index with segment replication: it takes its primary's segments instead of indexing (ADR 0100).
    follows: bool,
    /// The records a following replica has in its WAL but not in its index, oldest first.
    pending: Vec<Record>,
    /// The repair whose last part has not arrived yet ([`repair::Repair`]).
    repair: Option<String>,
    /// The term whose primary's commit this copy holds as it is: none after a repair, which writes files of its own.
    segments_of: Option<u64>,
    /// This copy's files were removed or replaced ([`Shard::discard`]).
    discarded: bool,
}

impl Shard {
    /// Opens the shard in `dir` and recovers it (D3): replays every WAL record the last commit does not cover, then
    /// commits, so the WAL starts empty.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn open(dir: &Path, writer_memory: usize, mappings: &Mappings) -> io::Result<Self> {
        let opened = Store::open(&dir.join("tantivy"), writer_memory, mappings)?;
        Self::over(dir, opened, mappings)
    }

    /// [`Shard::open`] with a store that is `opened`, as [`Store::open`] answers it, wherever its files are.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub(crate) fn over(
        dir: &Path,
        (store, committed): (Store, u64),
        mappings: &Mappings,
    ) -> io::Result<Self> {
        let (wal, records) = Wal::open(&dir.join(WAL_DIR))?;
        let mappings = Arc::new(mappings.clone());
        let mut inner = Inner {
            mappings: Arc::clone(&mappings),
            store,
            wal,
            live: HashMap::new(),
            tombstones: HashMap::new(),
            next_seq_no: committed,
            last_refresh: Instant::now(),
            history: history::History::load(dir, committed)?,
            follows: false,
            pending: Vec::new(),
            repair: None,
            segments_of: None,
            discarded: false,
        };
        // Deletes the last commit covered are kept too: a crash may have come before the history was saved.
        for record in &records {
            inner.history.record(record);
        }
        let any_records = !records.is_empty();
        let replay: Vec<Record> = records
            .into_iter()
            .filter(|record| record.seq_no >= committed)
            .collect();
        if !replay.is_empty() {
            tracing::info!(
                "replaying {} WAL records in {}",
                replay.len(),
                dir.display()
            );
        }
        for record in replay {
            inner.next_seq_no = inner.next_seq_no.max(record.seq_no + 1);
            inner.apply(&record)?;
        }
        inner.commit()?;
        let view = inner.store.view();
        if any_records {
            // Records the last commit already covered: a crash came between that commit and the WAL truncation.
            inner.wal.truncate()?;
        }
        Ok(Self {
            inner: Mutex::new(inner),
            view,
            mappings: Mutex::new(mappings),
            counters: counters::Counters::default(),
            number: 0,
            dir: dir.to_path_buf(),
            replication: None,
            order: Mutex::new(()),
            watch: None,
            term: term::Term::default(),
            remote: None,
            elsewhere: 0,
        })
    }

    /// This shard, as shard `number` of its index.
    #[must_use]
    pub fn with_number(self, number: u32) -> Self {
        Self { number, ..self }
    }

    /// This shard, its writes seen as `watch` says.
    #[must_use]
    pub fn with_watch(self, watch: watch::Watch) -> Self {
        Self {
            watch: Some(watch),
            ..self
        }
    }

    /// The shard's number in its index, from 0.
    #[must_use]
    pub fn number(&self) -> u32 {
        self.number
    }

    /// This shard, `bytes` of whose segments are in a repository.
    #[must_use]
    pub(crate) fn with_elsewhere(self, bytes: u64) -> Self {
        Self {
            elsewhere: bytes,
            ..self
        }
    }

    /// The bytes of the shard: its tantivy index, on disk or in a snapshot's repository, and its WAL.
    #[must_use]
    pub fn size_on_disk(&self) -> u64 {
        self.elsewhere
            + crate::engine::dir_size(&self.dir.join("tantivy"))
            + crate::engine::dir_size(&self.dir.join(WAL_DIR))
    }

    /// Writes document `id`: `decide` sees its current state and returns the change, or an error that leaves
    /// everything as it was. The change is in the WAL and fsynced when this returns `Ok` (D1).
    ///
    /// # Errors
    ///
    /// The error `decide` returns, or `i_o_exception` when the WAL or tantivy fails.
    pub fn write<F>(&self, id: &str, decide: F) -> Result<Written, IndexError>
    where
        F: FnOnce(Option<&StoredDoc>) -> Result<Change, IndexError>,
    {
        self.write_routed(id, None, decide)
    }

    /// [`Shard::write`] of a document with a custom `routing`, which it keeps (ADR 0097).
    ///
    /// # Errors
    ///
    /// Those of [`Shard::write`].
    pub fn write_routed<F>(
        &self,
        id: &str,
        routing: Option<String>,
        decide: F,
    ) -> Result<Written, IndexError>
    where
        F: FnOnce(Option<&StoredDoc>) -> Result<Change, IndexError>,
    {
        self.write_one(Write::new(id.to_owned(), Box::new(decide)).routed(routing))
    }

    /// Writes one document, on its own.
    ///
    /// # Errors
    ///
    /// As [`Self::write`].
    pub fn write_one(&self, write: Write<'_>) -> Result<Written, IndexError> {
        self.write_all(vec![write])
            .pop()
            .unwrap_or_else(|| Err(io::Error::other("a batch of one wrote nothing").into()))
    }

    /// Writes several documents in order, as one WAL append and one fsync (group commit, D1). Each operation sees the
    /// state the earlier ones in the batch left. Returns one result per operation, in order; a refused operation
    /// changes nothing and the others go on. Each document keeps the routing it has (ADR 0097).
    pub fn write_batch(&self, ops: Vec<(String, Decide<'_>)>) -> Vec<Result<Written, IndexError>> {
        self.write_all(
            ops.into_iter()
                .map(|(id, decide)| Write::new(id, decide).keeping_routing())
                .collect(),
        )
    }

    /// [`Shard::write_batch`] for writes that may carry a generated id (ADR 0083).
    pub fn write_all(&self, ops: Vec<Write<'_>>) -> Vec<Result<Written, IndexError>> {
        let started = Instant::now();
        let mut seen = Vec::new();
        let (mut results, records) = match &self.replication {
            Some(replication) => self.exclusive(|| {
                let (mut results, records) = self.write_locked(ops, &mut seen);
                if !records.is_empty() {
                    let replicated =
                        replication
                            .to
                            .replicate(&replication.uuid, self.number, &records);
                    for result in &mut results {
                        if let Ok(written) = result
                            && written.outcome != Outcome::Noop
                        {
                            match &replicated {
                                Ok(replicas) => written.copies += replicas,
                                Err(err) => *result = Err(err.clone()),
                            }
                        }
                    }
                }
                (results, records)
            }),
            None => self.write_locked(ops, &mut seen),
        };
        self.log(&mut results, records);
        if let Some(watch) = &self.watch {
            watch.report(self.number, &seen, &results);
        }
        self.counters.writes(&results, started.elapsed());
        results
    }

    /// Writes `ops` under the shard lock; returns the results and the WAL records written, and puts the writes the
    /// watcher wants in `seen`.
    fn write_locked(
        &self,
        ops: Vec<Write<'_>>,
        seen: &mut Vec<watch::Seen>,
    ) -> (Vec<Result<Written, IndexError>>, Vec<Record>) {
        let mut inner = self.lock();
        let ready = if inner.discarded {
            Err(IndexError::shard_unavailable(&self.term.uuid, self.number))
        } else {
            self.lead(&mut inner)
        };
        let term = match ready {
            Ok(term) => term,
            Err(failed) => {
                return (
                    ops.iter().map(|_| Err(failed.clone())).collect(),
                    Vec::new(),
                );
            }
        };
        let mut batch = Batch {
            term,
            seen: self.watch.as_ref().and_then(watch::Watch::collector),
            ..Batch::default()
        };
        let mut results = Vec::with_capacity(ops.len());
        for op in ops {
            results.push(inner.plan(&mut batch, op));
        }
        if batch.records.is_empty() {
            return (results, Vec::new());
        }
        if let Err(err) = inner.wal.append(&batch.records) {
            let failed = IndexError::from(err);
            let results = results
                .into_iter()
                .map(|result| match result {
                    Ok(written) if written.outcome != Outcome::Noop => Err(failed.clone()),
                    other => other,
                })
                .collect();
            return (results, Vec::new());
        }
        inner.next_seq_no += batch.records.len() as u64;
        seen.extend(batch.seen.take().unwrap_or_default());
        for (record, generated) in batch.records.iter().zip(&batch.generated) {
            if let Err(err) = inner.apply_as(record, *generated) {
                let failed = IndexError::from(err);
                for result in &mut results {
                    if matches!(result, Ok(written) if written.seq_no == record.seq_no && written.outcome != Outcome::Noop)
                    {
                        *result = Err(failed.clone());
                    }
                }
            }
        }
        (results, batch.records)
    }

    /// Makes every write so far visible to search: a tantivy commit, after which the WAL it covers is deleted (D5).
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn refresh(&self) -> io::Result<()> {
        self.counters.refresh();
        let before = {
            let mut inner = self.lock();
            let before = inner.store.committed();
            inner.commit()?;
            before
        };
        self.publish_since(before);
        Ok(())
    }

    /// Refreshes when there are changes and `interval` has passed since the last refresh (`None`: never), or when
    /// the WAL has grown past 64 MiB.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn refresh_if_due(&self, interval: Option<Duration>) -> io::Result<()> {
        let mut inner = self.lock();
        let due = interval.is_some_and(|interval| inner.last_refresh.elapsed() >= interval);
        let changed = !inner.live.is_empty() && !inner.follows;
        if changed && (due || inner.wal.total_bytes() >= MAX_WAL_BYTES) {
            self.counters.refresh();
            let before = inner.store.committed();
            inner.commit()?;
            drop(inner);
            self.publish_since(before);
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.mappings = Arc::clone(&self.current_mappings());
        inner
    }
}

impl Inner {
    fn current(&self, id: &str) -> io::Result<Option<StoredDoc>> {
        match self.live.get(id) {
            Some(doc) => Ok(doc.clone()),
            None => self.store.lookup(id),
        }
    }

    /// The version of a recent delete of `id`, if it is younger than [`GC_DELETES`].
    fn tombstone(&mut self, id: &str) -> Option<u64> {
        self.tombstones
            .retain(|_, (_, deleted)| deleted.elapsed() < GC_DELETES);
        self.tombstones.get(id).map(|(version, _)| *version)
    }

    /// Applies an operation that is already in the WAL to tantivy and the live map.
    fn apply(&mut self, record: &Record) -> io::Result<()> {
        self.apply_as(record, false)
    }

    /// [`Inner::apply`]; a `generated` id adds its document without deleting an older one first (ADR 0083).
    fn apply_as(&mut self, record: &Record, generated: bool) -> io::Result<()> {
        match (&record.op, &record.source) {
            (Op::Index, Some(source)) => {
                let doc = StoredDoc {
                    source: source.clone(),
                    version: record.version,
                    seq_no: record.seq_no,
                    routing: record.routing.clone(),
                };
                let values = fields::indexed(&self.mappings, &record.id, source);
                let indexed = if generated {
                    self.store.add(&record.id, &doc, &values)
                } else {
                    self.store.put(&record.id, &doc, &values)
                };
                self.or_index_later(indexed);
                self.tombstones.remove(&record.id);
                self.live.insert(record.id.clone(), Some(doc));
            }
            (Op::Delete, _) => {
                let removed = self.store.remove(&record.id);
                self.or_index_later(removed);
                self.history.record(record);
                self.tombstones
                    .insert(record.id.clone(), (record.version, Instant::now()));
                self.live.insert(record.id.clone(), None);
            }
            (Op::Index, None) => {
                return Err(io::Error::other(format!(
                    "WAL record {} indexes [{}] without a source",
                    record.seq_no, record.id
                )));
            }
        }
        Ok(())
    }

    /// Commits tantivy with the next `seq_no` as payload, forgets the live map and deletes the WAL it covered (D5).
    /// Without writes since the last commit (an empty live map) there is nothing to do, nor on a replica that takes
    /// its primary's segments, nor on a discarded copy, whose files are no longer its own.
    fn commit(&mut self) -> io::Result<()> {
        if self.live.is_empty() || self.follows || self.discarded {
            return Ok(());
        }
        self.settle()?;
        self.index_lost()?;
        self.store.commit(self.next_seq_no)?;
        self.history.save()?;
        self.live.clear();
        self.last_refresh = Instant::now();
        self.wal.truncate()
    }
}

#[cfg(test)]
mod tests;
