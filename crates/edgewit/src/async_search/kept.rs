//! The results that outlive their searches: one file each in `<data_dir>/async_searches`, so they survive a restart and
//! take no memory. What decides who may read a result and for how long is kept in memory too.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use edgewit_core::atomic_file;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Outcome, Owner};

/// The directory under `data_dir`.
const DIR: &str = "async_searches";

/// What a search is besides its result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// When it started, in epoch milliseconds.
    pub started: i64,
    /// When its result may go.
    pub expires: i64,
    pub owner: Owner,
}

/// A file.
#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    about: About,
    #[serde(flatten)]
    outcome: Outcome,
}

/// Where the files are.
#[derive(Debug)]
enum Place {
    Directory(PathBuf),
    /// For a node without a `data_dir`, as tests have.
    Memory(BTreeMap<String, Vec<u8>>),
}

impl Place {
    fn write(&mut self, id: &str, bytes: Vec<u8>) -> io::Result<()> {
        match self {
            Self::Directory(dir) => {
                atomic_file::create_dir_all(dir)?;
                atomic_file::write(dir, id, &bytes)
            }
            Self::Memory(files) => {
                files.insert(id.to_owned(), bytes);
                Ok(())
            }
        }
    }

    fn read(&self, id: &str) -> io::Result<Vec<u8>> {
        match self {
            Self::Directory(dir) => atomic_file::read(&dir.join(id)),
            Self::Memory(files) => files
                .get(id)
                .cloned()
                .ok_or_else(|| io::ErrorKind::NotFound.into()),
        }
    }

    fn remove(&mut self, id: &str) {
        match self {
            Self::Directory(dir) => {
                if let Err(err) = fs::remove_file(dir.join(id)) {
                    tracing::warn!("cannot delete the result of an asynchronous search: {err}");
                }
            }
            Self::Memory(files) => {
                files.remove(id);
            }
        }
    }
}

/// The kept results. Every method but [`Kept::about`] may wait for the disk.
#[derive(Debug)]
pub struct Kept {
    known: Mutex<BTreeMap<String, About>>,
    /// Locked before `known` by whoever changes a file, so that the two agree.
    place: Mutex<Place>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            known: Mutex::default(),
            place: Mutex::new(Place::Memory(BTreeMap::new())),
        }
    }
}

impl Kept {
    /// Those in `data_dir`. A file that cannot be read stays where it is, and its result is not known.
    ///
    /// # Errors
    ///
    /// The directory cannot be listed.
    pub fn load(data_dir: &Path) -> io::Result<Self> {
        let dir = data_dir.join(DIR);
        let mut known = BTreeMap::new();
        let files = match fs::read_dir(&dir) {
            Ok(files) => files.collect::<io::Result<Vec<_>>>()?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(err) => return Err(err),
        };
        for file in files {
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            if Path::new(&name).extension().is_some() {
                // One that a crash left half written.
                fs::remove_file(file.path())?;
                continue;
            }
            let about = atomic_file::read(&file.path())
                .and_then(|bytes| serde_json::from_slice::<About>(&bytes).map_err(io::Error::from));
            match about {
                Ok(about) => {
                    known.insert(name, about);
                }
                Err(err) => tracing::warn!(
                    "cannot read {}, the result of an asynchronous search: {err}",
                    file.path().display()
                ),
            }
        }
        Ok(Self {
            known: Mutex::new(known),
            place: Mutex::new(Place::Directory(dir)),
        })
    }

    fn known(&self) -> MutexGuard<'_, BTreeMap<String, About>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn place(&self) -> MutexGuard<'_, Place> {
        self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is known of the search `id`, if its result is kept.
    #[must_use]
    pub fn about(&self, id: &str) -> Option<About> {
        self.known().get(id).cloned()
    }

    /// Keeps `outcome` as the result of the search `id`.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn insert(&self, id: &str, about: About, outcome: Outcome) -> io::Result<()> {
        let stored = Stored { about, outcome };
        let bytes = serde_json::to_vec(&stored)?;
        self.place().write(id, bytes)?;
        self.known().insert(id.to_owned(), stored.about);
        Ok(())
    }

    /// The result of the search `id`, if it is kept.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn read(&self, id: &str) -> io::Result<Option<(About, Outcome)>> {
        let place = self.place();
        let Some(about) = self.about(id) else {
            return Ok(None);
        };
        let stored: Stored = serde_json::from_slice(&place.read(id)?)?;
        Ok(Some((about, stored.outcome)))
    }

    /// Keeps the result of the search `id` until `expires`.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written.
    pub fn extend(&self, id: &str, expires: i64) -> io::Result<()> {
        let mut place = self.place();
        let Some(mut about) = self.about(id) else {
            return Ok(());
        };
        about.expires = expires;
        let mut stored: Value = serde_json::from_slice(&place.read(id)?)?;
        stored["expires"] = expires.into();
        place.write(id, serde_json::to_vec(&stored)?)?;
        self.known().insert(id.to_owned(), about);
        Ok(())
    }

    /// Deletes the result of the search `id`: whether there was one.
    pub fn remove(&self, id: &str) -> bool {
        let mut place = self.place();
        let was_known = self.known().remove(id).is_some();
        if was_known {
            place.remove(id);
        }
        was_known
    }

    /// Deletes the results that expired before `now`.
    pub fn sweep(&self, now: i64) {
        let mut place = self.place();
        self.known().retain(|id, about| {
            let stays = about.expires > now;
            if !stays {
                place.remove(id);
            }
            stays
        });
    }
}

#[cfg(test)]
mod tests;
