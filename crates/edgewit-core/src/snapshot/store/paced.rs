//! A repository whose snapshots are written, or read for a restore, at a pace (ADR 0469).

use std::{io, sync::Arc};

use super::{Object, Store};
use crate::pace::Pace;

/// A store that waits before it writes or before it returns what it read.
#[derive(Debug)]
pub struct Paced {
    files: Arc<dyn Store>,
    pace: Arc<Pace>,
    /// How many bytes it writes and reads in a second; 0 is no limit.
    written: u64,
    read: u64,
    chunk: usize,
}

impl Paced {
    /// `files`, written at `rate` bytes a second.
    #[must_use]
    pub fn writes(files: Arc<dyn Store>, pace: Arc<Pace>, rate: u64) -> Self {
        Self {
            files,
            pace,
            written: rate,
            read: 0,
            chunk: usize::MAX,
        }
    }

    /// `files`, read at `rate` bytes a second.
    #[must_use]
    pub fn reads(files: Arc<dyn Store>, pace: Arc<Pace>, rate: u64) -> Self {
        Self {
            files,
            pace,
            written: 0,
            read: rate,
            chunk: usize::MAX,
        }
    }

    /// This store, asking for chunks of `bytes` at most.
    #[must_use]
    pub fn with_chunks_of(self, bytes: usize) -> Self {
        Self {
            chunk: bytes,
            ..self
        }
    }
}

impl Store for Paced {
    fn location(&self) -> String {
        self.files.location()
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let bytes = self.files.read(key)?;
        if let Some(bytes) = &bytes {
            self.pace.wait(bytes.len(), self.read);
        }
        Ok(bytes)
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        self.pace.wait(bytes.len(), self.written);
        self.files.write(key, bytes)
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        self.files.touch(key)
    }

    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        self.files.size(key)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        self.files.remove(key)
    }

    fn chunk_id(&self, chunk: &[u8]) -> io::Result<String> {
        self.files.chunk_id(chunk)
    }

    fn is_chunk(&self, id: &str, chunk: &[u8]) -> io::Result<bool> {
        self.files.is_chunk(id, chunk)
    }

    fn chunk_bytes(&self) -> usize {
        self.chunk
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<Object>> {
        self.files.list(prefix)
    }

    fn children(&self, prefix: &str) -> io::Result<Vec<String>> {
        self.files.children(prefix)
    }

    fn remove_all(&self, prefix: &str) -> io::Result<()> {
        self.files.remove_all(prefix)
    }
}

#[cfg(test)]
mod tests;
