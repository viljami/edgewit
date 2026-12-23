//! The snapshot management policies and their metadata (ADR 0072), kept in `<data_dir>/sm.json` and replaced
//! atomically on every change, like the catalog. OpenSearch keeps both as documents of `.opendistro-ism-config`; the
//! API shows the same `_seq_no`, `_primary_term` and `_version` bookkeeping.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Policy, schedule::Schedule};
use crate::{
    atomic_file,
    error::{ErrorKind, IndexError},
};

pub const FILE: &str = "sm.json";

/// The suffix of a policy's document id.
const DOC_SUFFIX: &str = "-sm-policy";

/// A policy, its bookkeeping and where its workflows are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub policy: Policy,
    pub seq_no: u64,
    pub version: u64,
    pub meta: Metadata,
}

/// Where a policy's creation and deletion workflows are.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Metadata {
    pub creation: Option<Workflow>,
    pub deletion: Option<Workflow>,
}

/// One workflow's state machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    /// `CREATION_START`, `CREATION_CONDITION_MET`, `CREATING`, `CREATION_FINISHED`, or their `DELETION_` peers.
    pub current_state: String,
    /// The next scheduled run (epoch milliseconds).
    pub trigger_time: Option<i64>,
    /// The snapshots this run started.
    pub started: Option<Vec<String>>,
    pub latest_execution: Option<Execution>,
    /// The attempts left after a failure.
    pub retry: Option<u32>,
}

/// The latest run of a workflow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Execution {
    /// `IN_PROGRESS`, `SUCCESS`, `RETRYING`, `FAILED` or `TIME_LIMIT_EXCEEDED`.
    pub status: String,
    pub start_time: i64,
    pub end_time: Option<i64>,
    pub message: Option<String>,
    pub cause: Option<String>,
}

impl Workflow {
    /// A workflow waiting for its first run after `now`.
    fn start(state: &str, schedule: &Value, now: i64) -> Self {
        Self {
            current_state: state.to_owned(),
            trigger_time: Schedule::parse(schedule)
                .ok()
                .and_then(|schedule| schedule.next_after(now)),
            started: None,
            latest_execution: None,
            retry: None,
        }
    }

    fn render(&self) -> Value {
        let mut out = json!({"current_state": self.current_state, "trigger": {}});
        if let Some(time) = self.trigger_time {
            out["trigger"]["time"] = json!(time);
        }
        if let Some(started) = &self.started {
            out["started"] = json!(started);
        }
        if let Some(execution) = &self.latest_execution {
            let mut rendered =
                json!({"status": execution.status, "start_time": execution.start_time});
            if let Some(end) = execution.end_time {
                rendered["end_time"] = json!(end);
            }
            let mut info = Map::new();
            if let Some(message) = &execution.message {
                info.insert("message".to_owned(), json!(message));
            }
            if let Some(cause) = &execution.cause {
                info.insert("cause".to_owned(), json!(cause));
            }
            if !info.is_empty() {
                rendered["info"] = Value::Object(info);
            }
            out["latest_execution"] = rendered;
        }
        if let Some(count) = self.retry {
            out["retry"] = json!({"count": count});
        }
        out
    }
}

impl Metadata {
    /// The metadata of a new policy: each workflow waits for its first run after `now`.
    #[must_use]
    pub fn new(policy: &Policy, now: i64) -> Self {
        Self {
            creation: policy
                .creation
                .as_ref()
                .map(|creation| Workflow::start("CREATION_START", &creation.schedule, now)),
            deletion: policy
                .deletion
                .as_ref()
                .map(|deletion| Workflow::start("DELETION_START", &deletion.schedule, now)),
        }
    }
}

impl Entry {
    /// The policy's document id.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}{DOC_SUFFIX}", self.policy.name)
    }

    /// The create, update and get answer; in a list, without `_version`.
    #[must_use]
    pub fn render(&self, with_version: bool) -> Value {
        let mut out = json!({
            "_id": self.id(),
            "_seq_no": self.seq_no,
            "_primary_term": 1,
            "sm_policy": self.policy.render(),
        });
        if with_version {
            out["_version"] = json!(self.version);
        }
        out
    }

    /// The `_explain` entry.
    #[must_use]
    pub fn explain(&self) -> Value {
        let mut out = json!({"name": self.policy.name});
        if let Some(creation) = &self.meta.creation {
            out["creation"] = creation.render();
        }
        if let Some(deletion) = &self.meta.deletion {
            out["deletion"] = deletion.render();
        }
        out["policy_seq_no"] = json!(self.seq_no);
        out["policy_primary_term"] = json!(1);
        out["enabled"] = json!(self.policy.enabled);
        out
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Registry {
    next_seq_no: u64,
    policies: BTreeMap<String, Entry>,
}

/// The policies of a node.
#[derive(Debug)]
pub struct Policies {
    dir: PathBuf,
    /// `None` until [`Policies::load`]: the API waits for recovery, as document APIs do.
    registry: Mutex<Option<Registry>>,
}

/// OpenSearch's 404 for a policy that does not exist.
#[must_use]
pub fn not_found() -> IndexError {
    IndexError::of(
        ErrorKind::StatusException,
        "Snapshot management policy not found",
    )
}

fn conflict(reason: String) -> IndexError {
    IndexError::of(ErrorKind::VersionConflictEngineException, reason)
}

impl Policies {
    /// Policies kept in `data_dir`; nothing is read until [`Policies::load`].
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
            registry: Mutex::new(None),
        }
    }

    /// Reads `sm.json`, if there is one.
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

    /// Reads `sm.json` again when it was read before (a cluster manager published a new one).
    ///
    /// # Errors
    ///
    /// As [`Policies::load`].
    pub fn reload(&self) -> io::Result<()> {
        if self.lock().is_some() {
            self.load()?;
        }
        Ok(())
    }

    /// Creates `policy`, its workflows waiting for their first runs after `now`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 409 `version_conflict_engine_exception` when the policy exists, or `i_o_exception`.
    pub fn create(&self, policy: Policy, now: i64) -> Result<Entry, IndexError> {
        self.change(|registry| {
            if let Some(existing) = registry.policies.get(&policy.name) {
                return Err(conflict(format!(
                    "[{}]: version conflict, document already exists (current version [{}])",
                    existing.id(),
                    existing.version
                )));
            }
            let entry = Entry {
                seq_no: registry.next_seq_no,
                version: 1,
                meta: Metadata::new(&policy, now),
                policy,
            };
            registry.next_seq_no += 1;
            registry
                .policies
                .insert(entry.policy.name.clone(), entry.clone());
            Ok(entry)
        })
    }

    /// Replaces the policy of `policy`'s name when it is at `if_seq_no` and primary term `if_primary_term`. Its
    /// workflows start again from their next runs after `now`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 409 `version_conflict_engine_exception` when the policy is missing or elsewhere, or
    /// `i_o_exception`.
    pub fn update(
        &self,
        policy: Policy,
        if_seq_no: u64,
        if_primary_term: u64,
        now: i64,
    ) -> Result<Entry, IndexError> {
        let id = format!("{}{DOC_SUFFIX}", policy.name);
        self.change(|registry| {
            let required = format!("[{id}]: version conflict, required seqNo [{if_seq_no}], primary term [{if_primary_term}].");
            let Some(existing) = registry.policies.get(&policy.name) else {
                return Err(conflict(format!("{required} but no document was found")));
            };
            if existing.seq_no != if_seq_no || if_primary_term != 1 {
                return Err(conflict(format!(
                    "{required} current document has seqNo [{}] and primary term [1]",
                    existing.seq_no
                )));
            }
            let entry = Entry {
                seq_no: registry.next_seq_no,
                version: existing.version + 1,
                meta: Metadata::new(&policy, now),
                policy,
            };
            registry.next_seq_no += 1;
            registry.policies.insert(entry.policy.name.clone(), entry.clone());
            Ok(entry)
        })
    }

    /// # Errors
    ///
    /// 404 `status_exception` "Snapshot management policy not found".
    pub fn get(&self, name: &str) -> Result<Entry, IndexError> {
        self.read(|registry| registry.policies.get(name).cloned().ok_or_else(not_found))?
    }

    /// Every policy, by name.
    ///
    /// # Errors
    ///
    /// While recovering.
    pub fn list(&self) -> Result<Vec<Entry>, IndexError> {
        self.read(|registry| registry.policies.values().cloned().collect())
    }

    /// Removes the policy `name`.
    ///
    /// # Errors
    ///
    /// 404 `status_exception` when there is none, or `i_o_exception`.
    pub fn delete(&self, name: &str) -> Result<Entry, IndexError> {
        self.change(|registry| {
            let mut entry = registry.policies.remove(name).ok_or_else(not_found)?;
            entry.version += 1;
            entry.seq_no = registry.next_seq_no;
            registry.next_seq_no += 1;
            Ok(entry)
        })
    }

    /// Starts or stops the policy `name` at `now`. A started policy's workflows wait for their next runs.
    ///
    /// # Errors
    ///
    /// 404 `status_exception` when there is none, or `i_o_exception`.
    pub fn set_enabled(&self, name: &str, enabled: bool, now: i64) -> Result<(), IndexError> {
        self.change(|registry| {
            let entry = registry.policies.get_mut(name).ok_or_else(not_found)?;
            if entry.policy.enabled == enabled {
                return Ok(());
            }
            entry.policy.enabled = enabled;
            entry.policy.last_updated_time = now;
            entry.policy.enabled_time = enabled.then_some(now);
            if enabled {
                entry.meta = Metadata::new(&entry.policy, now);
            }
            entry.version += 1;
            entry.seq_no = registry.next_seq_no;
            registry.next_seq_no += 1;
            Ok(())
        })
    }

    /// Sets the metadata of the policy `name` when it is still at `seq_no`: a run does not undo a change made
    /// meanwhile.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn set_meta(&self, name: &str, seq_no: u64, meta: Metadata) -> Result<(), IndexError> {
        self.change(|registry| {
            if let Some(entry) = registry.policies.get_mut(name)
                && entry.seq_no == seq_no
            {
                entry.meta = meta;
            }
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
        let mut next = registry.clone();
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
