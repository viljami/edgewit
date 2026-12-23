//! A commit in a repository as the directory of a tantivy index (ADR 0143). Its files are read a part at a time,
//! through the node's [`Cache`]; nothing can be written.

use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use tantivy::{
    HasLen,
    directory::{
        Directory, DirectoryLock, FileHandle, Lock, OwnedBytes, WatchCallback, WatchHandle,
        WritePtr,
        error::{DeleteError, LockError, OpenReadError, OpenWriteError},
    },
};

use super::cache::Cache;
use crate::remote::{File, Manifest, PART, Segments};

/// The file that names a commit's segments.
const META: &str = "meta.json";

/// A shard's segments, as one of its commits holds them.
#[derive(Debug, Clone)]
pub struct Remote {
    segments: Segments,
    commit: Arc<Manifest>,
    cache: Arc<Cache>,
}

impl Remote {
    #[must_use]
    pub fn new(segments: Segments, commit: Manifest, cache: Arc<Cache>) -> Self {
        Self {
            segments,
            commit: Arc::new(commit),
            cache,
        }
    }

    /// The bytes of the commit's files.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.commit.files.iter().map(|file| file.size).sum()
    }

    fn file(&self, path: &Path) -> Option<&File> {
        let name = path.to_str()?;
        self.commit.files.iter().find(|file| file.name == name)
    }
}

/// A file of the commit.
#[derive(Debug)]
struct Handle {
    segments: Segments,
    cache: Arc<Cache>,
    file: File,
    len: usize,
}

impl HasLen for Handle {
    fn len(&self) -> usize {
        self.len
    }
}

impl Handle {
    fn part(&self, number: u64) -> io::Result<Arc<dyn FileHandle>> {
        let key = self.segments.part_key(&self.file, number);
        self.cache.part(&key, || {
            let part = self.segments.read(&self.file, number)?;
            part.ok_or_else(|| io::Error::other(format!("[{key}] is past the end")))
        })
    }
}

impl FileHandle for Handle {
    fn read_bytes(&self, range: Range<usize>) -> io::Result<OwnedBytes> {
        if range.is_empty() {
            return Ok(OwnedBytes::empty());
        }
        let size = usize::try_from(PART).map_err(io::Error::other)?;
        let (first, last) = (range.start / size, (range.end - 1) / size);
        let within = |number: usize| {
            let start = number * size;
            range.start.saturating_sub(start)..(range.end - start).min(size)
        };
        if first == last {
            return self.part(first as u64)?.read_bytes(within(first));
        }
        let mut bytes = Vec::with_capacity(range.len());
        for number in first..=last {
            let part = self.part(number as u64)?.read_bytes(within(number))?;
            bytes.extend_from_slice(&part);
        }
        Ok(OwnedBytes::new(bytes))
    }
}

fn read_only() -> io::Error {
    io::Error::other("an index searched from a snapshot takes no writes")
}

impl Directory for Remote {
    fn get_file_handle(&self, path: &Path) -> Result<Arc<dyn FileHandle>, OpenReadError> {
        let file = self.file(path);
        let file = file.ok_or_else(|| OpenReadError::FileDoesNotExist(path.to_owned()))?;
        let len = usize::try_from(file.size)
            .map_err(|err| OpenReadError::wrap_io_error(io::Error::other(err), path.to_owned()))?;
        Ok(Arc::new(Handle {
            segments: self.segments.clone(),
            cache: Arc::clone(&self.cache),
            file: file.clone(),
            len,
        }))
    }

    fn delete(&self, path: &Path) -> Result<(), DeleteError> {
        Err(DeleteError::IoError {
            io_error: Arc::new(read_only()),
            filepath: path.to_owned(),
        })
    }

    fn exists(&self, path: &Path) -> Result<bool, OpenReadError> {
        Ok(path == Path::new(META) || self.file(path).is_some())
    }

    fn open_write(&self, path: &Path) -> Result<WritePtr, OpenWriteError> {
        Err(OpenWriteError::wrap_io_error(read_only(), path.to_owned()))
    }

    fn atomic_read(&self, path: &Path) -> Result<Vec<u8>, OpenReadError> {
        if path == Path::new(META) {
            return Ok(self.commit.meta.clone().into_bytes());
        }
        Err(OpenReadError::FileDoesNotExist(PathBuf::from(path)))
    }

    fn atomic_write(&self, _: &Path, _: &[u8]) -> io::Result<()> {
        Err(read_only())
    }

    fn sync_directory(&self) -> io::Result<()> {
        Ok(())
    }

    /// Nothing changes the files, so readers need no lock; a writer gets none.
    fn acquire_lock(&self, lock: &Lock) -> Result<DirectoryLock, LockError> {
        if lock.is_blocking {
            return Ok(DirectoryLock::from(Box::new(())));
        }
        Err(LockError::wrap_io_error(read_only()))
    }

    fn watch(&self, _: WatchCallback) -> tantivy::Result<WatchHandle> {
        Ok(WatchHandle::empty())
    }
}

#[cfg(test)]
mod tests;
