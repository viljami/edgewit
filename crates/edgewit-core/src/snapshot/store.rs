//! Where a repository keeps its files (ADR 0068): a flat space of keys, `/`-separated, as an object store has. An
//! `fs` repository maps each key to a file under its directory; other repository types map keys to objects. The
//! snapshot layout ([`super::layout`]) and its chunks ([`super::blobs`]) reach a repository only through this.

use std::{
    fmt::Debug,
    fs::File,
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::blobs;
use crate::name::is_plain_dir;

pub mod paced;
pub mod sealed;

/// An object of a store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    /// Its whole key.
    pub key: String,
    pub size: u64,
    /// When it was last written or touched.
    pub modified: SystemTime,
}

/// A repository's files.
pub trait Store: Send + Sync + Debug {
    /// Where the store is, as messages name it: a directory, or a bucket and path.
    fn location(&self) -> String;

    /// The object `key`, if there is one.
    ///
    /// # Errors
    ///
    /// It cannot be read.
    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>>;

    /// Writes `bytes` as the object `key`, whole: a reader sees the old object or the new one.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()>;

    /// Marks the object `key` as just written, so a cleanup keeps it; whether it exists.
    ///
    /// # Errors
    ///
    /// It cannot be reached.
    fn touch(&self, key: &str) -> io::Result<bool>;

    /// The size of the object `key`, if there is one.
    ///
    /// # Errors
    ///
    /// It cannot be reached.
    fn size(&self, key: &str) -> io::Result<Option<u64>>;

    /// Removes the object `key`; nothing when there is none.
    ///
    /// # Errors
    ///
    /// It cannot be removed.
    fn remove(&self, key: &str) -> io::Result<()>;

    /// The name of the chunk of documents `chunk`, 64 hexadecimal digits that only its content decides.
    ///
    /// # Errors
    ///
    /// The name cannot be derived.
    fn chunk_id(&self, chunk: &[u8]) -> io::Result<String> {
        Ok(blobs::hash(chunk))
    }

    /// Whether `id` is a name of `chunk` here. In an encrypted repository it is by its hash in a snapshot from before.
    ///
    /// # Errors
    ///
    /// The names cannot be derived.
    fn is_chunk(&self, id: &str, chunk: &[u8]) -> io::Result<bool> {
        Ok(blobs::hash(chunk) == id)
    }

    /// The most bytes a new chunk may have.
    fn chunk_bytes(&self) -> usize {
        usize::MAX
    }

    /// Every object whose key starts with `prefix/`.
    ///
    /// # Errors
    ///
    /// The store cannot be listed.
    fn list(&self, prefix: &str) -> io::Result<Vec<Object>>;

    /// The names directly under `prefix` (the whole store when it is empty) that more keys continue, as a
    /// directory's subdirectories.
    ///
    /// # Errors
    ///
    /// The store cannot be listed.
    fn children(&self, prefix: &str) -> io::Result<Vec<String>>;

    /// Removes every object whose key starts with `prefix/`, which must not be empty.
    ///
    /// # Errors
    ///
    /// An empty prefix, or an object cannot be removed.
    fn remove_all(&self, prefix: &str) -> io::Result<()> {
        no_root(prefix)?;
        for object in self.list(prefix)? {
            self.remove(&object.key)?;
        }
        Ok(())
    }
}

/// A shared store is a store, so `&Arc<dyn Store>` passes where `&dyn Store` is asked for.
impl<T: Store + ?Sized> Store for std::sync::Arc<T> {
    fn location(&self) -> String {
        (**self).location()
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        (**self).read(key)
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        (**self).write(key, bytes)
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        (**self).touch(key)
    }

    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        (**self).size(key)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        (**self).remove(key)
    }

    fn chunk_id(&self, chunk: &[u8]) -> io::Result<String> {
        (**self).chunk_id(chunk)
    }

    fn is_chunk(&self, id: &str, chunk: &[u8]) -> io::Result<bool> {
        (**self).is_chunk(id, chunk)
    }

    fn chunk_bytes(&self) -> usize {
        (**self).chunk_bytes()
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<Object>> {
        (**self).list(prefix)
    }

    fn children(&self, prefix: &str) -> io::Result<Vec<String>> {
        (**self).children(prefix)
    }

    fn remove_all(&self, prefix: &str) -> io::Result<()> {
        (**self).remove_all(prefix)
    }
}

/// Refuses the empty prefix, which would name the whole store.
fn no_root(prefix: &str) -> io::Result<()> {
    if prefix.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "will not remove the whole store",
        ));
    }
    Ok(())
}

/// An `fs` repository's directory.
#[derive(Debug, Clone)]
pub struct FsStore {
    root: PathBuf,
}

impl FsStore {
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
        }
    }

    /// The file of `key` (the directory itself for an empty key); refused unless every part is a plain name, so no
    /// key leaves the directory.
    fn path(&self, key: &str) -> io::Result<PathBuf> {
        let mut path = self.root.clone();
        if key.is_empty() {
            return Ok(path);
        }
        for part in key.split('/') {
            if !is_plain_dir(part) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("not a plain key: {key}"),
                ));
            }
            path.push(part);
        }
        Ok(path)
    }
}

impl Store for FsStore {
    fn location(&self) -> String {
        self.root.display().to_string()
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.path(key)?) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.path(key)?;
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "an empty key"));
        };
        crate::atomic_file::create_dir_all(dir)?;
        crate::atomic_file::write_shared(dir, &name.to_string_lossy(), bytes)
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        match File::options().write(true).open(self.path(key)?) {
            Ok(file) => {
                file.set_modified(SystemTime::now())?;
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }

    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        match std::fs::metadata(self.path(key)?) {
            Ok(metadata) if metadata.is_file() => Ok(Some(metadata.len())),
            Ok(_) => Ok(None),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        match std::fs::remove_file(self.path(key)?) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<Object>> {
        let mut objects = Vec::new();
        let mut pending = vec![(self.path(prefix)?, prefix.to_owned())];
        while let Some((dir, key)) = pending.pop() {
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            };
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let child = if key.is_empty() {
                    name
                } else {
                    format!("{key}/{name}")
                };
                let metadata = match entry.metadata() {
                    Ok(metadata) => metadata,
                    // A write renamed it, or a delete removed it, since the directory was read.
                    Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                    Err(err) => return Err(err),
                };
                if metadata.is_dir() {
                    pending.push((entry.path(), child));
                } else if metadata.is_file() {
                    objects.push(Object {
                        key: child,
                        size: metadata.len(),
                        modified: metadata.modified()?,
                    });
                }
            }
        }
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(objects)
    }

    fn children(&self, prefix: &str) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(self.path(prefix)?) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    fn remove_all(&self, prefix: &str) -> io::Result<()> {
        no_root(prefix)?;
        match std::fs::remove_dir_all(self.path(prefix)?) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
