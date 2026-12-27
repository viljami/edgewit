//! The parts of segment files a node read from repositories, on its disk (ADR 0143): one file for each, up to
//! `node.search.cache.size` in all. The part read longest ago goes first. Those of the last run are used again.

use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tantivy::directory::{Directory, FileHandle, OwnedBytes};

use crate::{store::sealed, vault};

/// How many parts are read from repositories at once: requests for the same one always wait for each other.
const LANES: usize = 16;

/// The parts on this node's disk.
#[derive(Debug)]
pub struct Cache {
    dir: PathBuf,
    /// Maps the files into memory, so the kernel decides what of them stays there.
    files: Box<dyn Directory>,
    size: u64,
    parts: Mutex<Parts>,
    lanes: [Mutex<()>; LANES],
}

/// What a cache did since the node started, and what it holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub size: u64,
    pub used: u64,
    pub hits: u64,
    pub misses: u64,
    /// The bytes of the parts that had to go.
    pub evicted: u64,
}

#[derive(Debug, Default)]
struct Parts {
    /// The size of each part and when it was last read, in reads.
    held: HashMap<String, (u64, u64)>,
    /// The parts by when they were last read.
    order: BTreeMap<u64, String>,
    reads: u64,
    stats: CacheStats,
}

impl Parts {
    /// Notes a read of the part `name`; whether it is here.
    fn read(&mut self, name: &str) -> bool {
        let Some((_, at)) = self.held.get_mut(name) else {
            self.stats.misses += 1;
            return false;
        };
        self.stats.hits += 1;
        self.reads += 1;
        self.order.remove(at);
        *at = self.reads;
        self.order.insert(self.reads, name.to_owned());
        true
    }

    /// Notes the part `name` of `size` bytes, written again when its file was lost.
    fn add(&mut self, name: String, size: u64) {
        self.reads += 1;
        self.order.insert(self.reads, name.clone());
        self.stats.used += size;
        if let Some((lost, at)) = self.held.insert(name, (size, self.reads)) {
            self.stats.used -= lost;
            self.order.remove(&at);
        }
    }

    /// The parts to remove until the others fit into `limit` bytes. The one read last stays.
    fn evict(&mut self, limit: u64) -> Vec<String> {
        let mut gone = Vec::new();
        while self.stats.used > limit && self.order.len() > 1 {
            let Some((_, name)) = self.order.pop_first() else {
                break;
            };
            if let Some((size, _)) = self.held.remove(&name) {
                self.stats.used -= size;
                self.stats.evicted += size;
            }
            gone.push(name);
        }
        gone
    }

    /// Forgets every part. Returns their names and bytes.
    fn clear(&mut self) -> (Vec<String>, u64) {
        self.order.clear();
        let names = std::mem::take(&mut self.held).into_keys().collect();
        (names, std::mem::take(&mut self.stats.used))
    }
}

impl Cache {
    /// The cache of at most `size` bytes in `dir`, with the parts that are there already, the oldest first to go.
    ///
    /// # Errors
    ///
    /// `dir` cannot be created or read.
    pub fn open(dir: &Path, size: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut found = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // A part that was being written when the node ended.
            if name.contains('.') {
                fs::remove_file(entry.path())?;
                continue;
            }
            let file = entry.metadata()?;
            found.push((file.modified()?, name, file.len()));
        }
        found.sort();
        let mut parts = Parts::default();
        for (_, name, len) in found {
            parts.add(name, len);
        }
        let cache = Self {
            dir: dir.to_owned(),
            files: sealed::open(dir)?,
            size,
            parts: Mutex::new(parts),
            lanes: Default::default(),
        };
        cache.make_room();
        Ok(cache)
    }

    /// The part with key `key`, which `load` reads from its repository when it is not here.
    ///
    /// # Errors
    ///
    /// Those of `load`.
    pub fn part(
        &self,
        key: &str,
        load: impl FnOnce() -> io::Result<Vec<u8>>,
    ) -> io::Result<Arc<dyn FileHandle>> {
        let digest = Sha256::digest(key.as_bytes());
        let name = digest.iter().fold(String::new(), |mut name, byte| {
            let _ = write!(name, "{byte:02x}");
            name
        });
        if let Some(part) = self.held(&name) {
            return Ok(part);
        }
        let lane = &self.lanes[usize::from(digest[0]) % LANES];
        let _one_at_a_time = lane.lock().unwrap_or_else(PoisonError::into_inner);
        if self.lock().held.contains_key(&name)
            && let Some(part) = self.held(&name)
        {
            return Ok(part);
        }
        let bytes = load()?;
        match self.keep(&name, &bytes) {
            Ok(part) => Ok(part),
            Err(err) => {
                tracing::warn!("cannot keep a part of a snapshot in the cache: {err}");
                Ok(Arc::new(OwnedBytes::new(bytes)))
            }
        }
    }

    #[must_use]
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            size: self.size,
            ..self.lock().stats
        }
    }

    /// Removes every part. Returns the bytes they had; a search that reads one of them keeps it until it ends.
    ///
    /// # Errors
    ///
    /// A file cannot be removed.
    pub fn prune(&self) -> io::Result<u64> {
        let (names, bytes) = self.lock().clear();
        for name in names {
            match fs::remove_file(self.dir.join(&name)) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        Ok(bytes)
    }

    fn lock(&self) -> MutexGuard<'_, Parts> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn held(&self, name: &str) -> Option<Arc<dyn FileHandle>> {
        // Outside the lock the file may go before it is mapped: it is read from the repository again then.
        let here = self.lock().read(name);
        here.then(|| self.files.get_file_handle(Path::new(name)).ok())
            .flatten()
    }

    /// Writes the part `name` and maps it, so it stays readable when it has to go at once.
    fn keep(&self, name: &str, bytes: &[u8]) -> io::Result<Arc<dyn FileHandle>> {
        let new = self.dir.join(format!("{name}.new"));
        let sealed = vault::of(&new).map(|vault| vault.seal(bytes)).transpose()?;
        let bytes = sealed.as_deref().unwrap_or(bytes);
        fs::write(&new, bytes)?;
        fs::rename(&new, self.dir.join(name))?;
        let part = self.files.get_file_handle(Path::new(name));
        let part = part.map_err(io::Error::other)?;
        self.lock().add(name.to_owned(), bytes.len() as u64);
        self.make_room();
        Ok(part)
    }

    fn make_room(&self) {
        let gone = self.lock().evict(self.size);
        for name in gone {
            if let Err(err) = fs::remove_file(self.dir.join(&name)) {
                tracing::warn!("cannot remove a part of a snapshot from the cache: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
