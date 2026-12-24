//! The directory of a tantivy index: plain files mapped into memory, or, under an unlocked `data_dir`, sealed ones
//! (ADR 0160) that are decrypted where they are read.

use std::{fmt, io, io::Write, ops::Range, path::Path, sync::Arc};

use tantivy::{
    HasLen,
    directory::{
        AntiCallToken, Directory, DirectoryLock, FileHandle, Lock, OwnedBytes, TerminatingWrite,
        WatchCallback, WatchHandle, WritePtr,
        error::{DeleteError, LockError, OpenReadError, OpenWriteError},
    },
};

use super::files::Files;
use crate::vault::{
    self, Vault,
    format::{
        CHUNK, FileKey, HEADER, Header, Kind, SEALED_CHUNK, Sealer, content_len, open_chunks,
    },
};

/// The directory at `dir`, which must exist.
///
/// # Errors
///
/// `dir` cannot be opened.
pub fn open(dir: &Path) -> io::Result<Box<dyn Directory>> {
    Ok(over(Files::open(dir)?, dir))
}

/// The directory at `dir`, whose `files` are open.
pub fn over(files: Files, dir: &Path) -> Box<dyn Directory> {
    match vault::of(dir) {
        Some(vault) => Box::new(SealedDirectory { files, vault }),
        None => Box::new(files),
    }
}

/// A directory whose files are sealed.
#[derive(Debug, Clone)]
struct SealedDirectory {
    files: Files,
    vault: Arc<Vault>,
}

impl Directory for SealedDirectory {
    fn get_file_handle(&self, path: &Path) -> Result<Arc<dyn FileHandle>, OpenReadError> {
        let sealed = self.files.get_file_handle(path)?;
        SealedFile::open(sealed, &self.vault)
            .map(|file| Arc::new(file) as Arc<dyn FileHandle>)
            .map_err(|err| OpenReadError::wrap_io_error(err, path.to_path_buf()))
    }

    fn open_write(&self, path: &Path) -> Result<WritePtr, OpenWriteError> {
        let failed = |err| OpenWriteError::wrap_io_error(err, path.to_path_buf());
        let (header, key) = self.vault.create(Kind::File).map_err(failed)?;
        let out = self.files.open_write(path)?;
        let sealer = Sealer::new(out, &header, key).map_err(failed)?;
        Ok(io::BufWriter::new(Box::new(SealedWrite(sealer))))
    }

    fn atomic_read(&self, path: &Path) -> Result<Vec<u8>, OpenReadError> {
        let bytes = self.files.atomic_read(path)?;
        vault::content(Some(&self.vault), bytes)
            .map_err(|err| OpenReadError::wrap_io_error(err, path.to_path_buf()))
    }

    fn atomic_write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.files.atomic_write(path, &self.vault.seal(data)?)
    }

    fn delete(&self, path: &Path) -> Result<(), DeleteError> {
        self.files.delete(path)
    }

    fn exists(&self, path: &Path) -> Result<bool, OpenReadError> {
        self.files.exists(path)
    }

    fn sync_directory(&self) -> io::Result<()> {
        self.files.sync_directory()
    }

    fn acquire_lock(&self, lock: &Lock) -> Result<DirectoryLock, LockError> {
        self.files.acquire_lock(lock)
    }

    fn watch(&self, callback: WatchCallback) -> tantivy::Result<WatchHandle> {
        self.files.watch(callback)
    }
}

/// A sealed file, open for reading.
struct SealedFile {
    sealed: Arc<dyn FileHandle>,
    header: Header,
    key: FileKey,
    /// The bytes of its content.
    len: usize,
    vault: Arc<Vault>,
}

impl SealedFile {
    fn open(sealed: Arc<dyn FileHandle>, vault: &Arc<Vault>) -> io::Result<Self> {
        let start = sealed.read_bytes(0..HEADER.min(sealed.len()))?;
        let header = Header::read(&start)?
            .filter(|header| header.kind == Kind::File)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "the file is not encrypted")
            })?;
        let len = content_len(sealed.len() as u64)?;
        Ok(Self {
            key: vault.open(&header)?,
            len: usize::try_from(len).map_err(io::Error::other)?,
            sealed,
            header,
            vault: Arc::clone(vault),
        })
    }

    /// The content of chunks `first..=last`.
    fn chunks(&self, first: usize, last: usize) -> io::Result<OwnedBytes> {
        let part = (self.header.salt, first as u64, (last - first) as u64);
        if let Some(bytes) = self.vault.cache.get(&part) {
            return Ok(bytes);
        }
        let end = (HEADER + (last + 1) * SEALED_CHUNK).min(self.sealed.len());
        let sealed = self.sealed.read_bytes(HEADER + first * SEALED_CHUNK..end)?;
        let content = open_chunks(&self.key, &sealed, first as u64, self.len as u64)?;
        let bytes = OwnedBytes::new(content);
        self.vault.cache.put(part, &bytes);
        Ok(bytes)
    }
}

impl FileHandle for SealedFile {
    fn read_bytes(&self, range: Range<usize>) -> io::Result<OwnedBytes> {
        if range.is_empty() {
            return Ok(OwnedBytes::empty());
        }
        let first = range.start / CHUNK;
        let bytes = self.chunks(first, (range.end - 1) / CHUNK)?;
        let from = first * CHUNK;
        Ok(bytes.slice(range.start - from..range.end - from))
    }
}

impl HasLen for SealedFile {
    fn len(&self) -> usize {
        self.len
    }
}

impl fmt::Debug for SealedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedFile")
            .field("sealed", &self.sealed)
            .finish_non_exhaustive()
    }
}

/// Seals a file as tantivy writes it.
struct SealedWrite(Sealer<WritePtr>);

impl Write for SealedWrite {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl TerminatingWrite for SealedWrite {
    fn terminate_ref(&mut self, token: AntiCallToken) -> io::Result<()> {
        self.0.finish()?.terminate_ref(token)
    }
}

#[cfg(test)]
mod tests;
