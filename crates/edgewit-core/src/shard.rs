//! The documents of one index (ADR 0006): its tantivy [`Store`], its [`Wal`], and the live map that makes GET
//! real-time between commits.
//!
//! A write holds the shard lock from reading the current version to applying the change, so writes to one index are
//! serialized and each takes the next `_seq_no`. It is acknowledged only after its WAL record is fsynced (D1).

mod batch;
pub mod counters;
mod feed;
mod history;
pub mod maintenance;
mod outcome;
pub mod replica;

pub use batch::{Change, Decide, Write};
pub use feed::Feed;
pub use history::FILE as HISTORY_FILE;
pub use outcome::Outcome;

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use batch::Batch;

use crate::{
    error::IndexError,
    fields,
    mapping::Mappings,
    store::{Store, StoredDoc},
    wal::{Op, Record, Wal},
};

/// The WAL's directory inside a shard's directory.
pub const WAL_DIR: &str = "wal";

/// How long a delete is remembered for versioning: OpenSearch's `index.gc_deletes` default.
const GC_DELETES: Duration = Duration::from_secs(60);

/// A WAL this large commits even when `refresh_interval` is `-1`, so replay time and the live map stay bounded.
const MAX_WAL_BYTES: u64 = 64 << 20;

/// The result of a write: what happened, the document's version and `seq_no` after it, and how many copies hold it
/// (the primary and the replicas that applied it: `_shards.successful`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub outcome: Outcome,
    pub version: u64,
    pub seq_no: u64,
    pub copies: u64,
}

#[derive(Debug)]
pub struct Shard {
    inner: Mutex<Inner>,
    /// What `_stats` reports (T-154).
    pub counters: counters::Counters,
    /// The shard's number in its index, from 0 (ADR 0019).
    number: u32,
    dir: PathBuf,
    /// In a cluster, where the writes go besides this copy (ADR 0022).
    replication: Option<replica::Replication>,
    /// Held from a replicated write to its last replica, so the replicas get the writes in `_seq_no` order.
    order: Mutex<()>,
}

#[derive(Debug)]
struct Inner {
    /// The mappings new writes are indexed with.
    mappings: Mappings,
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
}

impl Shard {
    /// Opens the shard in `dir` and recovers it (D3): replays every WAL record the last commit does not cover, then
    /// commits, so the WAL starts empty.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn open(dir: &Path, writer_memory: usize, mappings: &Mappings) -> io::Result<Self> {
        let (store, committed) = Store::open(&dir.join("tantivy"), writer_memory, mappings)?;
        let (wal, records) = Wal::open(&dir.join(WAL_DIR))?;
        let mut inner = Inner {
            mappings: mappings.clone(),
            store,
            wal,
            live: HashMap::new(),
            tombstones: HashMap::new(),
            next_seq_no: committed,
            last_refresh: Instant::now(),
            history: history::History::load(dir, committed)?,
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
        if any_records {
            // Records the last commit already covered: a crash came between that commit and the WAL truncation.
            inner.wal.truncate()?;
        }
        Ok(Self {
            inner: Mutex::new(inner),
            counters: counters::Counters::default(),
            number: 0,
            dir: dir.to_path_buf(),
            replication: None,
            order: Mutex::new(()),
        })
    }

    /// This shard, as shard `number` of its index.
    #[must_use]
    pub fn with_number(self, number: u32) -> Self {
        Self { number, ..self }
    }

    /// The shard's number in its index, from 0.
    #[must_use]
    pub fn number(&self) -> u32 {
        self.number
    }

    /// The bytes the shard holds on disk: its tantivy index and its WAL.
    #[must_use]
    pub fn size_on_disk(&self) -> u64 {
        crate::engine::dir_size(&self.dir.join("tantivy"))
            + crate::engine::dir_size(&self.dir.join(WAL_DIR))
    }

    /// Document `id` as the last acknowledged write left it (D6: real-time).
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn get(&self, id: &str) -> io::Result<Option<StoredDoc>> {
        self.lock().current(id)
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
        self.write_batch(vec![(id.to_owned(), Box::new(decide))])
            .pop()
            .unwrap_or_else(|| Err(io::Error::other("a batch of one wrote nothing").into()))
    }

    /// Writes several documents in order, as one WAL append and one fsync (group commit, D1). Each operation sees the
    /// state the earlier ones in the batch left. Returns one result per operation, in order; a refused operation
    /// changes nothing and the others go on.
    pub fn write_batch(&self, ops: Vec<(String, Decide<'_>)>) -> Vec<Result<Written, IndexError>> {
        self.write_all(
            ops.into_iter()
                .map(|(id, decide)| Write::new(id, decide))
                .collect(),
        )
    }

    /// [`Shard::write_batch`] for writes that may carry a generated id (ADR 0083).
    pub fn write_all(&self, ops: Vec<Write<'_>>) -> Vec<Result<Written, IndexError>> {
        let started = Instant::now();
        let results = match &self.replication {
            Some(replication) => self.exclusive(|| {
                let (mut results, records) = self.write_locked(ops);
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
                results
            }),
            None => self.write_locked(ops).0,
        };
        self.counters.writes(&results, started.elapsed());
        results
    }

    /// Writes `ops` under the shard lock; returns the results and the WAL records written.
    fn write_locked(&self, ops: Vec<Write<'_>>) -> (Vec<Result<Written, IndexError>>, Vec<Record>) {
        let mut inner = self.lock();
        let mut batch = Batch::default();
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
        self.lock().commit()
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
        let changed = !inner.live.is_empty();
        if changed && (due || inner.wal.total_bytes() >= MAX_WAL_BYTES) {
            self.counters.refresh();
            inner.commit()?;
        }
        Ok(())
    }

    /// Deletes every document whose `field` dates are all before `cutoff_ms` (ADR 0012): commits pending writes, so
    /// they count too, then deletes and commits again when anything expired. Returns how many documents expired.
    /// Expiry takes no WAL record and no `_seq_no`: a crash before the commit loses nothing the next sweep would not
    /// delete again.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn expire(&self, field: &str, cutoff_ms: i64) -> io::Result<u64> {
        let mut inner = self.lock();
        inner.commit()?;
        let expired = inner.store.expire(field, cutoff_ms)?;
        if expired > 0 {
            let next_seq_no = inner.next_seq_no;
            inner.store.commit(next_seq_no)?;
        }
        Ok(expired)
    }

    /// Indexes the next writes with `mappings`, the index's mappings as they are now (`PUT /{index}/_mapping` adds
    /// fields; documents written before keep only the fields mapped then, as in OpenSearch).
    pub fn use_mappings(&self, mappings: &Mappings) {
        let mut inner = self.lock();
        if inner.mappings != *mappings {
            inner.mappings = mappings.clone();
        }
    }

    /// A searcher on the last refresh (D6: search sees refreshed writes only), or the one a scroll or point in time
    /// pinned when the search runs in one ([`crate::search::pinned`]).
    #[must_use]
    pub fn searcher(&self) -> tantivy::Searcher {
        crate::search::pinned::get(&self.dir).unwrap_or_else(|| self.lock().store.searcher())
    }

    /// This shard's searcher on the last refresh, to pin for a scroll or point in time, by its directory.
    #[must_use]
    pub fn pin(&self) -> (std::path::PathBuf, tantivy::Searcher) {
        (self.dir.clone(), self.lock().store.searcher())
    }

    /// Each segment's first global doc id in `searcher`, with the segments in the order they were written (#134).
    ///
    /// # Errors
    ///
    /// When a segment's first document cannot be read.
    pub fn bases(&self, searcher: &tantivy::Searcher) -> std::io::Result<Vec<u64>> {
        self.lock().store.bases(searcher)
    }

    /// The fields of the shard's schema that searches read.
    #[must_use]
    pub fn schema_fields(&self) -> crate::store::SchemaFields {
        self.lock().store.schema_fields()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Inner {
    /// Decides one operation of a batch against the state so far and queues its WAL record.
    /// A generated id is new: no lookup, no tombstone (ADR 0083).
    fn plan(&mut self, batch: &mut Batch, op: Write<'_>) -> Result<Written, IndexError> {
        let Write {
            id,
            decide,
            generated,
        } = op;
        let current = match batch.docs.get(&id) {
            Some(doc) => doc.clone(),
            None if generated => None,
            None => self.current(&id)?,
        };
        let change = decide(current.as_ref())?;
        let (op, source) = match change {
            Change::Noop => {
                let current = current.as_ref();
                return Ok(Written {
                    outcome: Outcome::Noop,
                    version: current.map_or(0, |doc| doc.version),
                    seq_no: current.map_or(0, |doc| doc.seq_no),
                    copies: 0,
                });
            }
            Change::Index(source) => (Op::Index, Some(source)),
            Change::Delete => (Op::Delete, None),
        };
        let previous = match &current {
            Some(doc) => Some(doc.version),
            None => match batch.deleted.get(&id) {
                Some(version) => Some(*version),
                None if generated => None,
                None => self.tombstone(&id),
            },
        };
        let version = previous.map_or(1, |version| version + 1);
        let outcome = match (op, &current) {
            (Op::Index, None) => Outcome::Created,
            (Op::Index, Some(_)) => Outcome::Updated,
            (Op::Delete, Some(_)) => Outcome::Deleted,
            (Op::Delete, None) => Outcome::NotFound,
        };
        let seq_no = self.next_seq_no + batch.records.len() as u64;
        let doc = source.clone().map(|source| StoredDoc {
            source,
            version,
            seq_no,
        });
        if doc.is_none() {
            batch.deleted.insert(id.clone(), version);
        }
        batch.docs.insert(id.clone(), doc);
        batch.generated.push(generated);
        batch.records.push(Record {
            seq_no,
            op,
            id,
            version,
            source,
        });
        Ok(Written {
            outcome,
            version,
            seq_no,
            copies: 1,
        })
    }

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
                };
                let values = fields::extract(&self.mappings, source);
                if generated {
                    self.store.add(&record.id, &doc, &values)?;
                } else {
                    self.store.put(&record.id, &doc, &values)?;
                }
                self.tombstones.remove(&record.id);
                self.live.insert(record.id.clone(), Some(doc));
            }
            (Op::Delete, _) => {
                self.store.remove(&record.id)?;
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
    /// Without writes since the last commit (an empty live map) there is nothing to do.
    fn commit(&mut self) -> io::Result<()> {
        if self.live.is_empty() {
            return Ok(());
        }
        self.store.commit(self.next_seq_no)?;
        self.history.save()?;
        self.live.clear();
        self.last_refresh = Instant::now();
        self.wal.truncate()
    }
}

#[cfg(test)]
mod tests;
