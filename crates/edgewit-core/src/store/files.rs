//! An index's directory. Tantivy maps a file into memory once and gives every reader that mapping for as long as one uses
//! it, by the file's name. A copy may have to replace a file while a search reads it (ADR 0144); readers after that must
//! not get the old one.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use tantivy::directory::{
    Directory, DirectoryLock, FileHandle, Lock, MmapDirectory, WatchCallback, WatchHandle,
    WritePtr,
    error::{DeleteError, LockError, OpenReadError, OpenWriteError},
};

#[derive(Debug, Clone)]
pub struct Files {
    dir: PathBuf,
    mapped: Arc<RwLock<MmapDirectory>>,
}

impl Files {
    /// The directory `dir`, which exists.
    ///
    /// # Errors
    ///
    /// `dir` cannot be opened.
    pub fn open(dir: &Path) -> io::Result<Self> {
        let mapped = MmapDirectory::open(dir).map_err(io::Error::other)?;
        Ok(Self {
            dir: dir.to_owned(),
            mapped: Arc::new(RwLock::new(mapped)),
        })
    }

    fn mapped(&self) -> MmapDirectory {
        self.mapped
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Forgets the mappings when one of them is of `path`. Who reads them goes on doing so.
    fn forget(&self, path: &Path) -> io::Result<()> {
        let mut mapped = self.mapped.write().unwrap_or_else(PoisonError::into_inner);
        let known = mapped.get_cache_info().mmapped;
        if known.iter().any(|known| known.ends_with(path)) {
            *mapped = MmapDirectory::open(&self.dir).map_err(io::Error::other)?;
        }
        Ok(())
    }
}

impl Directory for Files {
    fn get_file_handle(&self, path: &Path) -> Result<Arc<dyn FileHandle>, OpenReadError> {
        self.mapped().get_file_handle(path)
    }

    fn delete(&self, path: &Path) -> Result<(), DeleteError> {
        self.mapped().delete(path)
    }

    fn exists(&self, path: &Path) -> Result<bool, OpenReadError> {
        self.mapped().exists(path)
    }

    fn open_write(&self, path: &Path) -> Result<WritePtr, OpenWriteError> {
        self.forget(path)
            .map_err(|err| OpenWriteError::wrap_io_error(err, path.to_owned()))?;
        self.mapped().open_write(path)
    }

    fn atomic_read(&self, path: &Path) -> Result<Vec<u8>, OpenReadError> {
        self.mapped().atomic_read(path)
    }

    fn atomic_write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.mapped().atomic_write(path, data)
    }

    fn sync_directory(&self) -> io::Result<()> {
        self.mapped().sync_directory()
    }

    fn acquire_lock(&self, lock: &Lock) -> Result<DirectoryLock, LockError> {
        self.mapped().acquire_lock(lock)
    }

    fn watch(&self, callback: WatchCallback) -> tantivy::Result<WatchHandle> {
        self.mapped().watch(callback)
    }
}

#[cfg(test)]
mod tests;
