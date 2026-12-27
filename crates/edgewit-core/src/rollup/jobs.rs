//! The rollup jobs and their state (ADR 0013), kept in `<data_dir>/rollups.json` and replaced atomically on every
//! change, like the catalog. OpenSearch keeps them as documents of `.opendistro-ism-config`; the API shows the same
//! `_seq_no`, `_primary_term` and `_version` bookkeeping.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Job, run::Windows};
use crate::{
    atomic_file,
    error::{ErrorKind, IndexError},
};

const FILE: &str = "rollups.json";

/// A job, its bookkeeping and its state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub job: Job,
    pub seq_no: u64,
    pub version: u64,
    pub meta: Metadata,
}

/// What `_explain` reports, and where the scheduler is.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Metadata {
    /// Set by the first run.
    pub metadata_id: Option<String>,
    pub status: Option<Status>,
    pub failure_reason: Option<String>,
    pub last_updated_time: i64,
    pub stats: Stats,
    /// A continuous job's next bucket to roll up (epoch milliseconds).
    pub next_window_start: Option<i64>,
    /// When the job runs next (epoch milliseconds).
    pub next_run: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Init,
    Started,
    Finished,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Stats {
    pub pages_processed: u64,
    pub documents_processed: u64,
    pub rollups_indexed: u64,
    pub index_time_in_millis: u64,
    pub search_time_in_millis: u64,
}

impl Stats {
    pub fn add(&mut self, other: Self) {
        self.pages_processed += other.pages_processed;
        self.documents_processed += other.documents_processed;
        self.rollups_indexed += other.rollups_indexed;
        self.index_time_in_millis += other.index_time_in_millis;
        self.search_time_in_millis += other.search_time_in_millis;
    }
}

impl Entry {
    /// The `PUT` and `GET` answer.
    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "_id": self.job.id,
            "_version": self.version,
            "_seq_no": self.seq_no,
            "_primary_term": 1,
            "rollup": self.job.render(self.meta.metadata_id.as_deref()),
        })
    }

    /// The `_explain` value: `null` metadata before the first run.
    #[must_use]
    pub fn explain(&self) -> Value {
        let Some(metadata_id) = &self.meta.metadata_id else {
            return json!({"metadata_id": self.job.metadata_id, "rollup_metadata": null});
        };
        let stats = self.meta.stats;
        let mut metadata = json!({
            "rollup_id": self.job.id,
            "last_updated_time": self.meta.last_updated_time,
            "status": self.meta.status.map(|status| json!(status)),
            "failure_reason": self.meta.failure_reason,
            "stats": {
                "pages_processed": stats.pages_processed,
                "documents_processed": stats.documents_processed,
                "rollups_indexed": stats.rollups_indexed,
                "index_time_in_millis": stats.index_time_in_millis,
                "search_time_in_millis": stats.search_time_in_millis,
            },
        });
        if let (true, Some(start)) = (self.job.continuous, self.meta.next_window_start) {
            // The end of the window is unknown for an interval that cannot be used.
            let end = Windows::of(&self.job).map(|windows| windows.next(start));
            metadata["continuous"] = json!({
                "next_window_start_time": start,
                "next_window_end_time": end.ok(),
            });
        }
        json!({"metadata_id": metadata_id, "rollup_metadata": metadata})
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Registry {
    next_seq_no: u64,
    jobs: BTreeMap<String, Entry>,
}

impl Registry {
    /// A write of `entry`'s job document: the next version and `_seq_no`.
    fn bump(&mut self, entry: &mut Entry) {
        entry.version += 1;
        entry.seq_no = self.next_seq_no;
        self.next_seq_no += 1;
    }
}

#[derive(Debug)]
pub struct Jobs {
    dir: PathBuf,
    /// `None` until [`Jobs::load`]: the API waits for recovery, as document APIs do.
    registry: Mutex<Option<Registry>>,
}

fn not_found(reason: String) -> IndexError {
    IndexError::of(ErrorKind::StatusException, reason)
}

impl Jobs {
    /// Jobs kept in `data_dir`; nothing is read until [`Jobs::load`].
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
            registry: Mutex::new(None),
        }
    }

    /// Reads `rollups.json`, if there is one.
    ///
    /// # Errors
    ///
    /// When it cannot be read or parsed.
    pub fn load(&self) -> io::Result<()> {
        let registry = match crate::atomic_file::read(&self.dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => Registry::default(),
            Err(err) => return Err(err),
        };
        *self.lock() = Some(registry);
        Ok(())
    }

    /// Reads `rollups.json` again when it was read before (a cluster manager published a new one).
    ///
    /// # Errors
    ///
    /// As [`Jobs::load`].
    pub fn reload(&self) -> io::Result<()> {
        if self.lock().is_some() {
            self.load()?;
        }
        Ok(())
    }

    /// Creates `job`, due at its first scheduled run after `now`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 409 `version_conflict_engine_exception` when the id exists, or `i_o_exception`.
    pub fn create(&self, job: Job, now: i64) -> Result<Entry, IndexError> {
        self.change(|registry| {
            if let Some(existing) = registry.jobs.get(&job.id) {
                return Err(IndexError::of(
                    ErrorKind::VersionConflictEngineException,
                    format!(
                        "[{}]: version conflict, document already exists (current version [{}])",
                        job.id, existing.version
                    ),
                ));
            }
            let entry = Entry {
                seq_no: registry.next_seq_no,
                version: 1,
                meta: Metadata {
                    next_run: job.schedule.next_after(now),
                    ..Metadata::default()
                },
                job,
            };
            registry.next_seq_no += 1;
            registry.jobs.insert(entry.job.id.clone(), entry.clone());
            Ok(entry)
        })
    }

    /// Replaces the job of the same id by `job`, whose first run comes after `now`. The state stays only with a job that
    /// names its `metadata_id`, as in OpenSearch.
    ///
    /// # Errors
    ///
    /// 404 "Rollup not found", 400 "Not allowed to modify […]", 409 `version_conflict_engine_exception` for a job of
    /// another `_seq_no` and `_primary_term` than `version`, or `i_o_exception`.
    pub fn replace(
        &self,
        job: Job,
        (seq_no, term): (i64, i64),
        now: i64,
    ) -> Result<Entry, IndexError> {
        self.change(|registry| {
            let Some(old) = registry.jobs.get(&job.id) else {
                return Err(not_found("Rollup not found".to_owned()));
            };
            let changed = job.changed(&old.job);
            if !changed.is_empty() {
                let why = format!("Not allowed to modify [{}]", changed.join(", "));
                return Err(IndexError::of(ErrorKind::RefusedStatusException, why));
            }
            if u64::try_from(seq_no) != Ok(old.seq_no) || term != 1 {
                return Err(IndexError::of(
                    ErrorKind::VersionConflictEngineException,
                    format!(
                        "[{}]: version conflict, required seqNo [{seq_no}], primary term [{term}]. current document has seqNo [{}] and primary term [1]",
                        job.id, old.seq_no
                    ),
                ));
            }
            let is_same = job.metadata_id.is_some() && job.metadata_id == old.meta.metadata_id;
            let meta = if is_same {
                old.meta.clone()
            } else {
                Metadata::default()
            };
            let mut entry = Entry {
                version: old.version,
                seq_no: old.seq_no,
                meta: Metadata {
                    next_run: job.schedule.next_after(now),
                    ..meta
                },
                job,
            };
            registry.bump(&mut entry);
            registry.jobs.insert(entry.job.id.clone(), entry.clone());
            Ok(entry)
        })
    }

    /// # Errors
    ///
    /// 404 `status_exception` "Rollup not found".
    pub fn get(&self, id: &str) -> Result<Entry, IndexError> {
        self.read(|registry| {
            registry
                .jobs
                .get(id)
                .cloned()
                .ok_or_else(|| not_found("Rollup not found".to_owned()))
        })?
    }

    /// Every job, by id.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends.
    pub fn list(&self) -> Result<Vec<Entry>, IndexError> {
        self.read(|registry| registry.jobs.values().cloned().collect())
    }

    /// # Errors
    ///
    /// 404 `status_exception` "Rollup <id> is not found", or `i_o_exception`.
    pub fn delete(&self, id: &str) -> Result<Entry, IndexError> {
        self.change(|registry| {
            let mut entry = registry
                .jobs
                .remove(id)
                .ok_or_else(|| not_found(format!("Rollup {id} is not found")))?;
            registry.bump(&mut entry);
            Ok(entry)
        })
    }

    /// `_start` (`enabled`) or `_stop`. A started job runs at its next scheduled time.
    ///
    /// # Errors
    ///
    /// 404 `status_exception` "Rollup not found", or `i_o_exception`.
    pub fn set_enabled(&self, id: &str, enabled: bool, now: i64) -> Result<(), IndexError> {
        self.update(id, |entry| {
            // OpenSearch rewrites the job document on every `_stop`, and on a `_start` of a stopped job.
            let rewrites = !enabled || !entry.job.enabled;
            entry.job.enabled = enabled;
            entry.job.enabled_time = enabled.then_some(now);
            entry.job.last_updated_time = now;
            if enabled {
                entry.meta.next_run = entry.job.schedule.next_after(now);
                if entry.meta.status == Some(Status::Stopped) {
                    entry.meta.status = Some(Status::Started);
                }
            } else if entry.meta.metadata_id.is_some() {
                entry.meta.status = Some(Status::Stopped);
            }
            u64::from(rewrites)
        })
    }

    /// The enabled jobs due at `now`.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends.
    pub fn due(&self, now: i64) -> Result<Vec<Entry>, IndexError> {
        self.read(|registry| {
            registry
                .jobs
                .values()
                .filter(|entry| entry.job.enabled && entry.meta.next_run <= now)
                .cloned()
                .collect()
        })
    }

    /// Records a run of job `id` that ended at `now`: `change` updates its state, and the job is due again one period
    /// later. A job deleted meanwhile is left deleted.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn finish_run(
        &self,
        id: &str,
        now: i64,
        change: impl FnOnce(&mut Entry),
    ) -> Result<(), IndexError> {
        match self.update(id, |entry| {
            // The first run writes its `metadata_id` into the job document, and disabling the job is another write.
            let (first, enabled) = (entry.meta.metadata_id.is_none(), entry.job.enabled);
            change(entry);
            entry.meta.last_updated_time = now;
            entry.meta.next_run = entry.job.schedule.next_after(now);
            u64::from(first && entry.meta.metadata_id.is_some())
                + u64::from(enabled && !entry.job.enabled)
        }) {
            Err(err) if err.kind == ErrorKind::StatusException => Ok(()),
            other => other,
        }
    }

    /// Changes the job `id`; `change` says how many times OpenSearch would have rewritten the job document, each a
    /// new version and `_seq_no`.
    fn update(&self, id: &str, change: impl FnOnce(&mut Entry) -> u64) -> Result<(), IndexError> {
        self.change(|registry| {
            let mut entry = registry
                .jobs
                .remove(id)
                .ok_or_else(|| not_found("Rollup not found".to_owned()))?;
            for _ in 0..change(&mut entry) {
                registry.bump(&mut entry);
            }
            registry.jobs.insert(id.to_owned(), entry);
            Ok(())
        })
    }

    fn read<T>(&self, read: impl FnOnce(&Registry) -> T) -> Result<T, IndexError> {
        let registry = self.lock();
        let registry = registry.as_ref().ok_or_else(IndexError::recovering)?;
        Ok(read(registry))
    }

    /// Applies `change` to a copy and commits it; memory changes only after the file does.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Registry) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let mut guard = self.lock();
        let registry = guard.as_mut().ok_or_else(IndexError::recovering)?;
        let mut next = Registry {
            next_seq_no: registry.next_seq_no,
            jobs: registry.jobs.clone(),
        };
        let result = change(&mut next)?;
        let bytes = serde_json::to_vec(&next).map_err(io::Error::other)?;
        atomic_file::write(&self.dir, FILE, &bytes)?;
        *registry = next;
        Ok(result)
    }

    fn lock(&self) -> MutexGuard<'_, Option<Registry>> {
        self.registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;
