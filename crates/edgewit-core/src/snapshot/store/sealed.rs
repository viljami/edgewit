//! An encrypted repository (ADR 0161). What is written is sealed as a file in `data_dir` is ([`crate::vault`]); what is
//! read is opened, unless it is from before the repository was encrypted. Keys stay readable, and with them the names
//! of snapshots and indices, but not chunks' hashes: they would tell which documents a chunk may hold.
//!
//! The first write leaves [`MARKER`], and from then on nothing is written plain. Else one node of a cluster that has no
//! key would put its shards there readable, and nobody would notice.

use std::{
    io,
    sync::{Arc, OnceLock},
};

use serde::{Deserialize, Serialize};

use super::{Object, Store, blobs};
use crate::vault::{self, Vault, format::Header};

/// The object that says that a repository is encrypted.
pub const MARKER: &str = "_encryption.json";

const NO_KEY: &str = "is encrypted: set encryption.repository_key_file";
const OTHER_KEY: &str = "is encrypted with another key than encryption.repository_key_file holds";

/// What [`MARKER`] holds.
#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    version: u32,
    /// The id of the key that new objects are sealed with.
    key: u32,
}

/// A repository's files, sealed with a vault if there is one.
#[derive(Debug)]
pub struct SealedStore {
    files: Arc<dyn Store>,
    vault: Option<Arc<Vault>>,
    /// Whether [`MARKER`] was found to allow writes.
    checked: OnceLock<()>,
}

impl SealedStore {
    #[must_use]
    pub fn new(files: Arc<dyn Store>, vault: Option<Arc<Vault>>) -> Self {
        Self {
            files,
            vault,
            checked: OnceLock::new(),
        }
    }

    /// Refuses a write that the repository's other nodes could not read, or that anyone could.
    fn check(&self) -> io::Result<()> {
        if self.checked.get().is_some() {
            return Ok(());
        }
        let marker = self.files.read(MARKER)?;
        let marker = marker.map(|bytes| serde_json::from_slice::<Marker>(&bytes));
        let known = marker
            .transpose()
            .map_err(io::Error::other)?
            .map(|marker| marker.key);
        match (&self.vault, known) {
            (None, Some(_)) => return Err(refused(NO_KEY)),
            (Some(vault), Some(key)) if vault.keys.get(key).is_none() => {
                return Err(refused(OTHER_KEY));
            }
            // Also once the key was changed: a node may have the new one alone.
            (Some(vault), known) if known != Some(vault.keys.newest()) => {
                let marker = Marker {
                    version: 1,
                    key: vault.keys.newest(),
                };
                let bytes = serde_json::to_vec(&marker).map_err(io::Error::other)?;
                self.files.write(MARKER, &bytes)?;
            }
            _ => {}
        }
        let _ = self.checked.set(());
        Ok(())
    }

    /// The content of an object that holds `bytes`.
    fn open(&self, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
        let Some(header) = Header::read(&bytes)? else {
            return Ok(bytes);
        };
        match &self.vault {
            None => Err(refused(NO_KEY)),
            Some(vault) if vault.keys.get(header.key_id).is_none() => Err(refused(OTHER_KEY)),
            vault => vault::content(vault.as_deref(), bytes),
        }
    }
}

fn refused(why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("the repository {why}"),
    )
}

impl Store for SealedStore {
    fn location(&self) -> String {
        self.files.location()
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        self.files
            .read(key)?
            .map(|bytes| self.open(bytes))
            .transpose()
            .map_err(|err| io::Error::new(err.kind(), format!("[{key}]: {err}")))
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        self.check()?;
        match &self.vault {
            Some(vault) => self.files.write(key, &vault.seal(bytes)?),
            None => self.files.write(key, bytes),
        }
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        self.files.touch(key)
    }

    /// Of an object from before the repository was encrypted, a little less than its size.
    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        let size = self.files.size(key)?;
        Ok(match self.vault {
            Some(_) => size.map(|size| vault::format::content_len(size).unwrap_or(size)),
            None => size,
        })
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        self.files.remove(key)
    }

    fn chunk_id(&self, chunk: &[u8]) -> io::Result<String> {
        match &self.vault {
            Some(vault) => {
                let newest = vault.keys.names(chunk).next().transpose()?;
                let newest = newest.ok_or_else(|| io::Error::other("there is no key"))?;
                Ok(blobs::hex(newest.as_ref()))
            }
            None => self.files.chunk_id(chunk),
        }
    }

    fn is_chunk(&self, id: &str, chunk: &[u8]) -> io::Result<bool> {
        for name in self.vault.iter().flat_map(|vault| vault.keys.names(chunk)) {
            if blobs::hex(name?.as_ref()) == id {
                return Ok(true);
            }
        }
        self.files.is_chunk(id, chunk)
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
