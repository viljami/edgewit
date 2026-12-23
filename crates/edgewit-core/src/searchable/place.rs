//! Where on a node's disk its [`Cache`] is, which opens when the first index is searched from a snapshot.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use super::cache::{Cache, CacheStats};

/// The directory in the data directory.
const DIR: &str = "searchable";

/// The cache and its size in bytes.
#[derive(Debug)]
pub struct Place {
    dir: PathBuf,
    open: Mutex<(u64, Option<Arc<Cache>>)>,
}

impl Place {
    /// The place in `data_dir`, for a cache without a limit until [`Place::limit`].
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join(DIR),
            open: Mutex::new((u64::MAX, None)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, (u64, Option<Arc<Cache>>)> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the cache hold `size` bytes. To be called before the first use.
    pub fn limit(&self, size: u64) {
        self.lock().0 = size;
    }

    /// The cache.
    ///
    /// # Errors
    ///
    /// Its directory cannot be created or read.
    pub fn get(&self) -> io::Result<Arc<Cache>> {
        let mut open = self.lock();
        if let Some(cache) = &open.1 {
            return Ok(Arc::clone(cache));
        }
        let cache = Arc::new(Cache::open(&self.dir.join("cache"), open.0)?);
        open.1 = Some(Arc::clone(&cache));
        Ok(cache)
    }

    /// Where segments are made before their upload.
    #[must_use]
    pub fn builds(&self) -> PathBuf {
        self.dir.join("builds")
    }

    /// Removes what a node that ended left of the segments it made.
    ///
    /// # Errors
    ///
    /// It cannot be removed.
    pub fn clean(&self) -> io::Result<()> {
        match fs::remove_dir_all(self.builds()) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }

    /// What the cache holds and did: nothing before it is open.
    #[must_use]
    pub fn stats(&self) -> CacheStats {
        let open = self.lock();
        open.1.as_ref().map_or_else(
            || CacheStats {
                size: open.0,
                ..CacheStats::default()
            },
            |cache| cache.stats(),
        )
    }
}

#[cfg(test)]
mod tests;
