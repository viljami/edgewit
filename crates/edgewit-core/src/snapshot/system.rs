//! System repositories (ADR 0142): those a node's `node.attr.remote_store.repository.*` define, for its remote-backed
//! indices. Requests list them and may keep snapshots in them, but not change or delete them.

use std::collections::BTreeMap;

use super::{Repositories, Repository, repository_error};
use crate::error::IndexError;

impl Repositories {
    /// Makes `system` this node's system repositories and creates their directories. The first call counts.
    ///
    /// # Errors
    ///
    /// A repository cannot be opened.
    pub fn set_system(&self, system: BTreeMap<String, Repository>) -> Result<(), IndexError> {
        for (name, repository) in &system {
            if repository.kind == "fs" {
                std::fs::create_dir_all(self.location(name, repository)?)?;
            } else {
                self.open(name, repository)?;
            }
        }
        let _ = self.system.set(system);
        Ok(())
    }

    pub(super) fn system(&self) -> &BTreeMap<String, Repository> {
        static NONE: BTreeMap<String, Repository> = BTreeMap::new();
        self.system.get().unwrap_or(&NONE)
    }

    /// Whether `name` is a system repository, which `new` leaves as it is.
    ///
    /// # Errors
    ///
    /// OpenSearch's `repository_exception` when `new` would change one.
    pub(super) fn is_unchanged(&self, name: &str, new: &Repository) -> Result<bool, IndexError> {
        let Some(old) = self.system().get(name) else {
            return Ok(false);
        };
        let text = |repository: &Repository, key: &str| {
            let value = repository.settings.get(key);
            value
                .and_then(|value| value.as_str())
                .unwrap_or("null")
                .to_owned()
        };
        let mut attributes = vec![("type".to_owned(), old.kind.clone(), new.kind.clone())];
        for key in old.settings.keys().chain(new.settings.keys()) {
            attributes.push((key.clone(), text(old, key), text(new, key)));
        }
        match attributes.iter().find(|(_, old, new)| old != new) {
            None => Ok(true),
            Some((key, old, new)) => Err(repository_error(
                name,
                &format!(
                    "trying to modify an unmodifiable attribute {key} of system repository from current value [{old}] \
                     to new value [{new}]"
                ),
            )),
        }
    }

    /// Refuses to delete a system repository.
    ///
    /// # Errors
    ///
    /// OpenSearch's `repository_exception`.
    pub(super) fn may_delete(&self, name: &str) -> Result<(), IndexError> {
        if self.system().contains_key(name) {
            return Err(repository_error(name, "cannot delete a system repository"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
