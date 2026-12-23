//! A primary of a remote-backed index and its repositories (ADR 0142). [`Shard::back_up`] uploads the last commit,
//! beside the shard's writes and searches. [`Shard::log`] uploads the records of each write before it is acknowledged;
//! writes that arrive while one uploads share the next upload.
//!
//! The first upload in a primary term is a commit of everything the shard holds, so what earlier terms logged is not
//! needed after it.

use std::{
    collections::HashSet,
    io,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use super::{Outcome, Shard, Written};
use crate::{
    error::IndexError,
    remote::{
        Commit, Segments,
        download::{Brought, download},
        log::Log,
    },
    store::CommitPoint,
    wal::Record,
};

pub mod stats;
use stats::{BackupStats, Lag, Stats, of_download};

/// The longest wait before a failed upload of a commit is tried again.
const MAX_WAIT: Duration = Duration::from_secs(30);

/// Where a shard uploads to, and how that went.
#[derive(Debug)]
pub struct Backup {
    segments: Segments,
    log: Log,
    /// Held during the upload of a commit, so one runs at a time.
    turn: Mutex<Turn>,
    /// The last primary term with an uploaded commit, 0 for none: records may follow it. Apart from `turn`, so that no
    /// write waits for the upload of a commit but a term's first.
    begun: AtomicU64,
    /// The index was deleted: nothing is uploaded any more.
    ended: AtomicBool,
    /// The writes whose records no upload took yet.
    waiting: Mutex<Vec<Waiting>>,
    /// Held during an upload of records, so one runs at a time.
    logging: Mutex<()>,
    commits: Mutex<Stats>,
    records: Mutex<Stats>,
    /// The last uploaded commit: which searcher first saw it, when it was made and the names of its files.
    last: Mutex<Last>,
    /// The download the shard was opened from.
    brought: OnceLock<(Stats, Stats)>,
}

#[derive(Debug, Default)]
struct Turn {
    /// The primary term of the last upload, and its commit, by the searcher that first saw it.
    uploaded: Option<(u64, u64)>,
    /// No upload before this moment, after one failed.
    not_before: Option<Instant>,
}

#[derive(Debug, Default)]
struct Last {
    generation: u64,
    made: Option<SystemTime>,
    files: HashSet<String>,
}

/// The records of one write, and how their upload ended.
#[derive(Debug)]
struct Waiting {
    term: u64,
    records: Vec<Record>,
    ended: Arc<OnceLock<Result<(), IndexError>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Backup {
    #[must_use]
    pub fn new(segments: Segments, log: Log) -> Self {
        Self {
            segments,
            log,
            turn: Mutex::default(),
            begun: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            waiting: Mutex::default(),
            logging: Mutex::default(),
            commits: Mutex::default(),
            records: Mutex::default(),
            last: Mutex::default(),
            brought: OnceLock::new(),
        }
    }
}

impl Backup {
    /// Writes the shard into `dir` for the primary of `term`, when `dir` holds none or it is to be `replace`d
    /// ([`download`]).
    ///
    /// # Errors
    ///
    /// Those of [`download`].
    pub fn download(
        &self,
        dir: &Path,
        memory: usize,
        term: (u64, bool),
    ) -> io::Result<Option<Brought>> {
        let brought = download(&self.segments, &self.log, dir, memory, term)?;
        if let Some(brought) = &brought {
            let _ = self.brought.set(of_download(brought));
        }
        Ok(brought)
    }

    /// Refuses an upload once the index was deleted.
    fn check(&self) -> io::Result<()> {
        if self.ended.load(Ordering::Acquire) {
            return Err(io::Error::other("the index was deleted"));
        }
        Ok(())
    }
}

impl Commit for Shard {
    fn point(&self) -> io::Result<CommitPoint> {
        self.commit_point()
    }

    fn read(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        self.read_segment_file(name, offset, len)
    }
}

impl Shard {
    /// This shard, uploading to `backup`.
    #[must_use]
    pub fn with_backup(self, backup: Option<Backup>) -> Self {
        Self {
            remote: backup,
            ..self
        }
    }

    /// Whether this shard has a repository.
    #[must_use]
    pub fn has_backup(&self) -> bool {
        self.remote.is_some()
    }

    /// What this shard's uploads and downloads did since it was opened; `None` when it has no repository.
    ///
    /// # Errors
    ///
    /// The last commit's files cannot be read.
    pub fn backup_stats(&self) -> io::Result<Option<BackupStats>> {
        let Some(backup) = &self.remote else {
            return Ok(None);
        };
        let lag = self.lag(backup)?;
        let commits = lock(&backup.commits).clone();
        Ok(Some(BackupStats {
            commits,
            records: lock(&backup.records).clone(),
            lag,
            brought: backup.brought.get().cloned(),
        }))
    }

    /// How far the last upload is behind.
    fn lag(&self, backup: &Backup) -> io::Result<Lag> {
        let generation = self.searcher().generation().generation_id();
        let files = self.commit_point()?.files;
        let committed = self.committed_at();
        let last = lock(&backup.last);
        let left = files.iter().filter(|(name, _)| !last.files.contains(name));
        let bytes = left.map(|(_, size)| size).sum();
        let commits = generation.saturating_sub(last.generation);
        Ok(Lag {
            committed,
            uploaded: last.made,
            commits: if last.made.is_none() {
                commits.max(1)
            } else {
                commits
            },
            bytes,
        })
    }

    /// Removes this shard from its repositories, because its index was deleted, once the uploads under way have ended.
    ///
    /// # Errors
    ///
    /// A repository cannot be reached; what it holds stays there.
    pub fn remove_backup(&self) -> io::Result<()> {
        let Some(backup) = &self.remote else {
            return Ok(());
        };
        backup.ended.store(true, Ordering::Release);
        let _records = lock(&backup.logging);
        let _commits = lock(&backup.turn);
        backup.segments.remove()?;
        backup.log.remove()
    }

    /// Uploads the last commit when this copy is the primary of a remote-backed index and the repository lacks it.
    /// Returns at once while another upload runs, and for a while after one failed: at first a second, twice as long
    /// after each further failure, up to [`MAX_WAIT`].
    ///
    /// # Errors
    ///
    /// The upload failed.
    pub fn back_up(&self) -> io::Result<bool> {
        let Some(backup) = &self.remote else {
            return Ok(false);
        };
        let Ok(term) = self.leads() else {
            return Ok(false);
        };
        let Ok(mut turn) = backup.turn.try_lock() else {
            return Ok(false);
        };
        if self.follows()
            || backup.ended.load(Ordering::Acquire)
            || turn.not_before.is_some_and(|at| Instant::now() < at)
        {
            return Ok(false);
        }
        self.upload(backup, &mut turn, term)
    }

    /// Commits what this primary holds and uploads it, after the upload that may be under way: its repository then
    /// holds every write as segments.
    ///
    /// # Errors
    ///
    /// This is not the primary of a remote-backed index, or the commit or the upload failed.
    pub fn back_up_all(&self) -> io::Result<()> {
        let backup = self
            .remote
            .as_ref()
            .ok_or_else(|| io::Error::other("the index is not remote-backed"))?;
        let term = self.leads().map_err(|err| io::Error::other(err.reason))?;
        let mut turn = lock(&backup.turn);
        self.lock_kept()?.commit()?;
        self.upload(backup, &mut turn, term).map(drop)
    }

    /// Uploads the last commit as the primary of `term`, unless `turn` says it is uploaded. Returns whether it did.
    fn upload(&self, backup: &Backup, turn: &mut Turn, term: u64) -> io::Result<bool> {
        backup.check()?;
        if turn.uploaded.is_none_or(|(uploaded, _)| uploaded != term) {
            self.lock_kept()?.commit()?;
        }
        // Before the upload: a commit made meanwhile is uploaded next time.
        let (generation, made) = (
            self.searcher().generation().generation_id(),
            self.committed_at(),
        );
        let seen = (term, generation);
        if turn.uploaded == Some(seen) {
            return Ok(false);
        }
        let planned = self.lag(backup)?.bytes;
        let started = Instant::now();
        let uploaded = backup.segments.upload(self, term);
        let mut stats = lock(&backup.commits);
        match uploaded {
            Ok((manifest, sent)) => {
                backup.begun.store(term, Ordering::Release);
                *turn = Turn {
                    uploaded: Some(seen),
                    not_before: None,
                };
                stats.failed_in_a_row = 0;
                if let Some(sent) = sent {
                    stats.succeeded(sent.bytes, started.elapsed());
                }
                drop(stats);
                *lock(&backup.last) = Last {
                    generation,
                    made,
                    files: manifest
                        .files
                        .iter()
                        .map(|file| file.name.clone())
                        .collect(),
                };
                if let Err(err) = backup.log.trim(&manifest) {
                    tracing::warn!("cannot remove uploaded records that a commit holds: {err}");
                }
                Ok(true)
            }
            Err(err) => {
                let wait = Duration::from_secs(1 << stats.failed_in_a_row.min(5)).min(MAX_WAIT);
                turn.not_before = Some(Instant::now() + wait);
                stats.failed(planned);
                Err(err)
            }
        }
    }

    /// Uploads `records`, just written as the primary, when the index is remote-backed: `results`, their writes, are
    /// acknowledged only then, and turn into errors when the upload fails.
    pub(super) fn log(&self, results: &mut [Result<Written, IndexError>], records: Vec<Record>) {
        let Some(backup) = self.remote.as_ref().filter(|_| !records.is_empty()) else {
            return;
        };
        let written = |result: &Result<Written, IndexError>| {
            let written = result.as_ref().ok()?;
            (written.outcome != Outcome::Noop).then_some(written.primary_term)
        };
        let Some(term) = results.iter().find_map(written) else {
            return;
        };
        if let Err(err) = self.log_or_wait(backup, term, records) {
            for result in results
                .iter_mut()
                .filter(|result| written(result).is_some())
            {
                *result = Err(err.clone());
            }
        }
    }

    /// Uploads `records` with every other write's that waits, or waits for the upload that takes them.
    fn log_or_wait(
        &self,
        backup: &Backup,
        term: u64,
        records: Vec<Record>,
    ) -> Result<(), IndexError> {
        let ended = Arc::new(OnceLock::new());
        lock(&backup.waiting).push(Waiting {
            term,
            records,
            ended: Arc::clone(&ended),
        });
        let _one_at_a_time = lock(&backup.logging);
        if let Some(ended) = ended.get() {
            return ended.clone();
        }
        let waiting = std::mem::take(&mut *lock(&backup.waiting));
        for together in waiting.chunk_by(|one, next| one.term == next.term) {
            let result = self.upload_records(backup, together);
            for write in together {
                let _ = write.ended.set(result.clone());
            }
        }
        ended.get().cloned().unwrap_or(Ok(()))
    }

    /// Uploads the records of `writes`, all of one primary term, after a commit in that term if it is the first.
    fn upload_records(&self, backup: &Backup, writes: &[Waiting]) -> Result<(), IndexError> {
        let Some(term) = writes.first().map(|write| write.term) else {
            return Ok(());
        };
        backup.check()?;
        if backup.begun.load(Ordering::Acquire) != term {
            self.upload(backup, &mut lock(&backup.turn), term)?;
        }
        let records: Vec<Record> = writes
            .iter()
            .flat_map(|write| write.records.clone())
            .collect();
        let started = Instant::now();
        let appended = backup.log.append(term, &records);
        let mut stats = lock(&backup.records);
        match &appended {
            Ok(bytes) => stats.succeeded(*bytes, started.elapsed()),
            Err(_) => stats.failed(
                records
                    .iter()
                    .map(|record| record.source.as_ref().map_or(0, String::len) as u64)
                    .sum(),
            ),
        }
        drop(stats);
        appended.map(drop).map_err(IndexError::from)
    }
}
