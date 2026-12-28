//! The ISM policies and the indices they manage (ADR 0016), kept in `<data_dir>/ism.json` and replaced atomically on
//! every change, like the catalog. OpenSearch keeps both as documents of `.opendistro-ism-config`; the API shows the
//! same `_seq_no`, `_primary_term` and `_version` bookkeeping.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{IsmTemplate, Policy, SCHEMA_VERSION, managed::Managed, rules};
use crate::{
    atomic_file,
    catalog::{IndexMeta, glob_matches},
    error::{ErrorKind, IndexError},
};

const FILE: &str = "ism.json";
/// The index OpenSearch keeps policies in, which its version conflicts name.
const CONFIG_INDEX: &str = ".opendistro-ism-config";
const CONFIG_UUID: &str = "_na_";

/// A policy and its document bookkeeping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub policy: Policy,
    pub seq_no: u64,
    pub version: u64,
}

impl Entry {
    /// The `PUT` answer, which nests `policy` twice and reports schema version 1, as OpenSearch 3.10.1 does.
    #[must_use]
    pub fn render_put(&self) -> Value {
        json!({
            "_id": self.policy.id,
            "_version": self.version,
            "_primary_term": 1,
            "_seq_no": self.seq_no,
            "policy": {"policy": self.policy.render(1)},
        })
    }

    /// The `GET` answer; in a list, without `_version`.
    #[must_use]
    pub fn render(&self, with_version: bool) -> Value {
        let mut out = json!({
            "_id": self.policy.id,
            "_seq_no": self.seq_no,
            "_primary_term": 1,
            "policy": self.policy.render(SCHEMA_VERSION),
        });
        if with_version {
            out["_version"] = json!(self.version);
        }
        out
    }
}

/// What `add` and `remove` answer: how many indices changed, and why the others did not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Changed {
    pub updated: usize,
    /// Each refused index's name, uuid and reason.
    pub failed: Vec<(String, String, String)>,
}

impl Changed {
    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "updated_indices": self.updated,
            "failures": !self.failed.is_empty(),
            "failed_indices": self.failed.iter().map(|(name, uuid, reason)| json!({
                "index_name": name,
                "index_uuid": uuid,
                "reason": reason,
            })).collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Registry {
    next_seq_no: u64,
    policies: BTreeMap<String, Entry>,
    managed: BTreeMap<String, Managed>,
}

/// The policies and managed indices, loaded from `ism.json` on first use.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    registry: Mutex<Option<Registry>>,
}

fn policy_missing(reason: impl Into<String>) -> IndexError {
    IndexError::of(ErrorKind::StatusException, reason)
}

fn conflict(reason: String) -> IndexError {
    IndexError {
        index: Some(CONFIG_INDEX.to_owned()),
        index_uuid: Some(CONFIG_UUID.to_owned()),
        shard: true,
        ..IndexError::of(ErrorKind::VersionConflictEngineException, reason)
    }
}

fn templates_overlap(mine: &IsmTemplate, theirs: &IsmTemplate) -> bool {
    mine.priority == theirs.priority
        && mine.index_patterns.iter().any(|a| {
            theirs
                .index_patterns
                .iter()
                .any(|b| glob_matches(a, b) || glob_matches(b, a))
        })
}

impl Store {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
            registry: Mutex::new(None),
        }
    }

    /// Creates the policy, or replaces it when `if_seq_no` names its current `_seq_no`. Returns the stored entry and
    /// whether it was created.
    ///
    /// # Errors
    ///
    /// 409 `version_conflict_engine_exception` as OpenSearch reports it, 400 `index_management_exception` for an
    /// `ism_template` that clashes with another policy's, `i_o_exception`.
    pub fn put(&self, policy: Policy, if_seq_no: Option<u64>) -> Result<(Entry, bool), IndexError> {
        self.change(|registry| {
            let id = policy.id.clone();
            let existing = registry.policies.get(&id);
            match (existing, if_seq_no) {
                (Some(entry), None) => {
                    return Err(conflict(format!(
                        "[{id}]: version conflict, document already exists (current version [{}])",
                        entry.version
                    )));
                }
                (Some(entry), Some(seq_no)) if seq_no != entry.seq_no => {
                    return Err(conflict(format!(
                        "[{id}]: version conflict, required seqNo [{seq_no}], primary term [1]. current document \
                         has seqNo [{}] and primary term [1]",
                        entry.seq_no
                    )));
                }
                (None, Some(seq_no)) => {
                    return Err(conflict(format!(
                        "[{id}]: version conflict, required seqNo [{seq_no}], primary term [1]. but no document was \
                         found"
                    )));
                }
                _ => {}
            }
            for mine in policy.ism_template.iter().flatten() {
                let clash = registry
                    .policies
                    .values()
                    .filter(|other| other.policy.id != id)
                    .flat_map(|other| other.policy.ism_template.iter().flatten())
                    .any(|theirs| templates_overlap(mine, theirs));
                if clash {
                    return Err(IndexError::of(
                        ErrorKind::IndexManagementException,
                        format!(
                            "New policy {id} has an ISM template with index pattern [{}] matching existing policy \
                             templates, please use a different priority than {}",
                            mine.index_patterns.join(", "),
                            mine.priority
                        ),
                    ));
                }
            }
            let created = existing.is_none();
            let entry = Entry {
                policy,
                seq_no: registry.next_seq_no,
                version: existing.map_or(0, |entry| entry.version) + 1,
            };
            registry.next_seq_no += 1;
            registry.policies.insert(id, entry.clone());
            Ok((entry, created))
        })
    }

    /// # Errors
    ///
    /// 404 `status_exception` "Policy not found"; `i_o_exception`.
    pub fn get(&self, id: &str) -> Result<Entry, IndexError> {
        self.read(|registry| registry.policies.get(id).cloned())?
            .ok_or_else(|| policy_missing("Policy not found"))
    }

    /// Every policy, by id.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn list(&self) -> Result<Vec<Entry>, IndexError> {
        self.read(|registry| registry.policies.values().cloned().collect())
    }

    /// Deletes the policy and returns its last `_version` and `_seq_no`. Indices it manages keep their copy.
    ///
    /// # Errors
    ///
    /// 404 `status_exception`; `i_o_exception`.
    pub fn delete(&self, id: &str) -> Result<(u64, u64), IndexError> {
        self.change(|registry| {
            let entry = registry
                .policies
                .remove(id)
                .ok_or_else(|| policy_missing(format!("Policy {id} is not found")))?;
            let seq_no = registry.next_seq_no;
            registry.next_seq_no += 1;
            Ok((entry.version + 1, seq_no))
        })
    }

    /// Puts `indices` under policy `policy_id`; an index that has a policy keeps it and is reported.
    ///
    /// # Errors
    ///
    /// 404 `status_exception` for a missing policy; `i_o_exception`.
    pub fn add(&self, indices: &[IndexMeta], policy_id: &str) -> Result<Changed, IndexError> {
        self.change(|registry| {
            if !registry.policies.contains_key(policy_id) {
                return Err(policy_missing(format!("Could not find policy={policy_id}")));
            }
            let mut changed = Changed::default();
            let rules = rules::get();
            for meta in indices {
                if meta.closed {
                    changed.failed.push((
                        meta.name.clone(),
                        meta.uuid.clone(),
                        "This index is closed".to_owned(),
                    ));
                    continue;
                }
                if rules.restricts(&meta.name) {
                    changed.failed.push((
                        meta.name.clone(),
                        meta.uuid.clone(),
                        "Matches restricted index pattern defined in the cluster setting".to_owned(),
                    ));
                    continue;
                }
                if registry.managed.get(&meta.name).is_some_and(|managed| managed.uuid == meta.uuid) {
                    changed.failed.push((
                        meta.name.clone(),
                        meta.uuid.clone(),
                        "This index already has a policy, use the update policy API to update index policies"
                            .to_owned(),
                    ));
                    continue;
                }
                registry.managed.insert(meta.name.clone(), manage(meta, policy_id));
                changed.updated += 1;
            }
            Ok(changed)
        })
    }

    /// Changes the entry of each of `indices` as `act` does, which answers whether it did, or why it cannot.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub(super) fn update(
        &self,
        indices: &[IndexMeta],
        mut act: impl FnMut(Option<&mut Managed>) -> Result<bool, &'static str>,
    ) -> Result<Changed, IndexError> {
        self.change(|registry| {
            let mut changed = Changed::default();
            for meta in indices {
                let managed = registry.managed.get_mut(&meta.name);
                match act(managed.filter(|managed| managed.uuid == meta.uuid)) {
                    Ok(true) => changed.updated += 1,
                    Ok(false) => {}
                    Err(why) => {
                        let (name, uuid) = (meta.name.clone(), meta.uuid.clone());
                        changed.failed.push((name, uuid, why.to_owned()));
                    }
                }
            }
            Ok(changed)
        })
    }

    /// Takes `indices` out of ISM.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn remove(&self, indices: &[IndexMeta]) -> Result<Changed, IndexError> {
        self.change(|registry| {
            let mut changed = Changed::default();
            for meta in indices {
                if registry
                    .managed
                    .get(&meta.name)
                    .is_some_and(|managed| managed.uuid == meta.uuid)
                {
                    registry.managed.remove(&meta.name);
                    changed.updated += 1;
                } else {
                    changed.failed.push((
                        meta.name.clone(),
                        meta.uuid.clone(),
                        "This index does not have a policy to remove".to_owned(),
                    ));
                }
            }
            Ok(changed)
        })
    }

    /// The managed entry of `meta`, if a policy manages it.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn managed(&self, meta: &IndexMeta) -> Result<Option<Managed>, IndexError> {
        self.read(|registry| {
            registry
                .managed
                .get(&meta.name)
                .filter(|managed| managed.uuid == meta.uuid)
                .cloned()
        })
    }

    /// Puts a new index under the policy whose `ism_template` matches it (a backing index by its stream's name) with the highest priority, when that
    /// template is older than the index, as OpenSearch does on index creation.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn on_created(&self, meta: &IndexMeta) -> Result<(), IndexError> {
        if rules::get().restricts(meta.stream().unwrap_or(&meta.name)) {
            return Ok(());
        }
        let creation_date = i64::try_from(meta.creation_date).unwrap_or(i64::MAX);
        let chosen = self.read(|registry| {
            registry
                .policies
                .values()
                .flat_map(|entry| {
                    entry
                        .policy
                        .ism_template
                        .iter()
                        .flatten()
                        .map(move |template| (template, &entry.policy.id))
                })
                .filter(|(template, _)| {
                    template.matches(meta.stream().unwrap_or(&meta.name))
                        && template.last_updated_time <= creation_date
                })
                .max_by_key(|(template, _)| template.priority)
                .map(|(_, id)| id.clone())
        })?;
        let Some(policy_id) = chosen else {
            return Ok(());
        };
        self.change(|registry| {
            registry
                .managed
                .insert(meta.name.clone(), manage(meta, &policy_id));
            Ok(())
        })
    }

    /// The managed indices, by name.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn all_managed(&self) -> Result<BTreeMap<String, Managed>, IndexError> {
        self.read(|registry| registry.managed.clone())
    }

    /// The policy `id` and its `_seq_no`, if it exists.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn policy(&self, id: &str) -> Result<Option<(Policy, u64)>, IndexError> {
        self.read(|registry| {
            registry
                .policies
                .get(id)
                .map(|entry| (entry.policy.clone(), entry.seq_no))
        })
    }

    /// Stores `managed` for `name` (or drops it for `None`) when the index still has the uuid it had.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn record(
        &self,
        name: &str,
        uuid: &str,
        managed: Option<Managed>,
    ) -> Result<(), IndexError> {
        self.change(|registry| {
            if registry
                .managed
                .get(name)
                .is_none_or(|current| current.uuid != uuid)
            {
                return Ok(());
            }
            match managed {
                Some(managed) => registry.managed.insert(name.to_owned(), managed),
                None => registry.managed.remove(name),
            };
            Ok(())
        })
    }

    fn read<T>(&self, view: impl FnOnce(&Registry) -> T) -> Result<T, IndexError> {
        let mut guard = self.lock();
        Ok(view(self.loaded(&mut guard)?))
    }

    fn change<T>(
        &self,
        apply: impl FnOnce(&mut Registry) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let mut guard = self.lock();
        let mut next = self.loaded(&mut guard)?.clone();
        let out = apply(&mut next)?;
        atomic_file::write(
            &self.dir,
            FILE,
            &serde_json::to_vec(&next).map_err(io::Error::other)?,
        )?;
        *guard = Some(next);
        Ok(out)
    }

    /// Forgets what was read, so the next use reads `ism.json` again (a cluster manager published a new one).
    pub fn reload(&self) {
        *self.lock() = None;
    }

    fn loaded<'a>(
        &self,
        guard: &'a mut MutexGuard<'_, Option<Registry>>,
    ) -> Result<&'a Registry, IndexError> {
        if guard.is_none() {
            let registry = match crate::atomic_file::read(&self.dir.join(FILE)) {
                Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
                Err(err) if err.kind() == io::ErrorKind::NotFound => Registry::default(),
                Err(err) => return Err(err.into()),
            };
            **guard = Some(registry);
        }
        Ok(guard
            .as_ref()
            .unwrap_or_else(|| unreachable!("loaded above")))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Registry>> {
        self.registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn manage(meta: &IndexMeta, policy_id: &str) -> Managed {
    Managed {
        uuid: meta.uuid.clone(),
        policy_id: policy_id.to_owned(),
        creation_date: i64::try_from(meta.creation_date).unwrap_or(i64::MAX),
        ..Managed::default()
    }
}

#[cfg(test)]
mod tests;
