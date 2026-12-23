//! Templates of one kind, by name, in a JSON file.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::{Serialize, de::DeserializeOwned};

use crate::{atomic_file, error::IndexError};

/// The templates of a kind, once they are read.
pub(super) type Guard<'a, T> = MutexGuard<'a, Option<BTreeMap<String, T>>>;

/// Templates, loaded from their file on first use.
#[derive(Debug)]
pub(super) struct Store<T> {
    dir: PathBuf,
    file: &'static str,
    map: Mutex<Option<BTreeMap<String, T>>>,
}

impl<T: Clone + Serialize + DeserializeOwned> Store<T> {
    pub(super) fn new(dir: &Path, file: &'static str) -> Self {
        Self {
            dir: dir.to_owned(),
            file,
            map: Mutex::new(None),
        }
    }

    /// Changes the templates and writes them, unless `apply` fails.
    pub(super) fn change(
        &self,
        apply: impl FnOnce(&mut BTreeMap<String, T>) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let mut guard = self.lock();
        let mut next = self.loaded(&mut guard)?.clone();
        apply(&mut next)?;
        atomic_file::write(
            &self.dir,
            self.file,
            &serde_json::to_vec(&next).map_err(io::Error::other)?,
        )?;
        *guard = Some(next);
        Ok(())
    }

    pub(super) fn loaded<'a>(
        &self,
        guard: &'a mut Guard<'_, T>,
    ) -> Result<&'a BTreeMap<String, T>, IndexError> {
        if guard.is_none() {
            let map = match atomic_file::read(&self.dir.join(self.file)) {
                Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
                Err(err) if err.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
                Err(err) => return Err(err.into()),
            };
            **guard = Some(map);
        }
        Ok(guard
            .as_ref()
            .unwrap_or_else(|| unreachable!("loaded above")))
    }

    /// Forgets the templates in memory, so the next use reads the file again (ADR 0022).
    pub(super) fn reload(&self) {
        *self.lock() = None;
    }

    pub(super) fn lock(&self) -> Guard<'_, T> {
        self.map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
