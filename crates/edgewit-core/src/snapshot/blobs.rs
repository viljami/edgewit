//! Incremental snapshots (ADR 0064): a shard's documents are stored as chunks shared by every snapshot of the
//! repository, as `_blobs/<sha256>.json` in its store, and each snapshot lists the chunks of each shard. A chunk ends
//! after a document whose line hashes to a boundary, so a change to a few documents changes only the chunks that hold
//! them, and a snapshot after it writes only those. A chunk no snapshot lists any more is removed when a snapshot is
//! deleted, or by `_cleanup`.

use std::{
    collections::HashSet,
    io::{self, BufRead},
    time::{Duration, SystemTime},
};

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::store::Store;
use crate::wal::Record;

/// The directory of the chunks, in the repository's location. Snapshot names may not start with `_`.
pub const DIR: &str = "_blobs";

/// The extension of a shard's list of chunks.
pub const LIST: &str = "blobs.json";

/// A chunk ends after a line whose hash has these low bits clear: about 1,024 documents a chunk.
const BOUNDARY: u64 = (1 << 10) - 1;

/// A chunk ends once it has this many bytes, however its lines hash.
const MAX_CHUNK: usize = 8 << 20;

/// How long a chunk is kept after it was last written or reused, though no snapshot lists it: a snapshot being taken
/// may list it once its shard is done.
pub const GRACE: Duration = Duration::from_secs(3600);

/// A number of files and their size, as `_snapshot/_status` counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    pub file_count: u64,
    pub size_in_bytes: u64,
}

impl Files {
    fn add(&mut self, bytes: usize) {
        self.file_count += 1;
        self.size_in_bytes += u64::try_from(bytes).unwrap_or(u64::MAX);
    }
}

/// A shard's chunks, as its `<shard>.blobs.json` holds them: in order, with what the snapshot that wrote them added
/// to the repository (`incremental`) and what they hold in all (`total`). Snapshots of 3.24.0 hold only the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum List {
    Described {
        blobs: Vec<String>,
        incremental: Files,
        total: Files,
        time_in_millis: u64,
    },
    Plain(Vec<String>),
}

impl List {
    /// The chunk ids, in order.
    #[must_use]
    pub fn blobs(&self) -> &[String] {
        match self {
            Self::Described { blobs, .. } | Self::Plain(blobs) => blobs,
        }
    }
}

/// What a cleanup removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Freed {
    pub blobs: u64,
    pub bytes: u64,
}

/// Writes `records` as chunks into `location`, only those the repository does not hold yet, holding one chunk at a time.
/// Returns the shard's list.
///
/// # Errors
///
/// A record cannot be read, or a chunk not written.
pub fn write(
    location: &dyn Store,
    records: impl IntoIterator<Item = io::Result<Record>>,
) -> io::Result<List> {
    let started = std::time::Instant::now();
    let (mut blobs, mut incremental, mut total) = (Vec::new(), Files::default(), Files::default());
    let mut chunk = Vec::new();
    let most = location.chunk_bytes().min(MAX_CHUNK);
    let mut flush = |chunk: &mut Vec<u8>| -> io::Result<()> {
        let (id, new) = store(location, chunk)?;
        total.add(chunk.len());
        if new {
            incremental.add(chunk.len());
        }
        blobs.push(id);
        chunk.clear();
        Ok(())
    };
    for record in records {
        let mut line = serde_json::to_vec(&record?)?;
        line.push(b'\n');
        // Only a smaller `chunk_size` is a limit that a chunk stays below; the chunks cut without one stay the same.
        if most < MAX_CHUNK && !chunk.is_empty() && chunk.len() + line.len() > most {
            flush(&mut chunk)?;
        }
        chunk.extend_from_slice(&line);
        if fnv(&line) & BOUNDARY == 0 || chunk.len() >= MAX_CHUNK {
            flush(&mut chunk)?;
        }
    }
    if !chunk.is_empty() {
        flush(&mut chunk)?;
    }
    Ok(List::Described {
        blobs,
        incremental,
        total,
        time_in_millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// What chunks `ids` hold in all, by the size of their files.
///
/// # Errors
///
/// A chunk is missing.
pub fn total(location: &dyn Store, ids: &[String]) -> io::Result<Files> {
    let mut files = Files::default();
    for id in ids {
        files.file_count += 1;
        files.size_in_bytes += location.size(&key(id)?)?.ok_or_else(|| missing(id))?;
    }
    Ok(files)
}

/// The records of the chunks `ids`, in order.
///
/// # Errors
///
/// A chunk is missing, cannot be read, or does not hold what was written: a chunk cut at the end of a line would
/// otherwise restore with documents missing.
pub fn read(location: &dyn Store, ids: &[String]) -> io::Result<Vec<Record>> {
    let mut records = Vec::new();
    for id in ids {
        let bytes = location.read(&key(id)?)?.ok_or_else(|| missing(id))?;
        if !location.is_chunk(id, &bytes)? {
            return Err(damaged(id));
        }
        for line in bytes.lines() {
            records.push(serde_json::from_str(&line?).map_err(io::Error::other)?);
        }
    }
    Ok(records)
}

/// Removes the chunks of `location` that no snapshot lists, complete or not, and that were not written or reused
/// within `grace`.
///
/// # Errors
///
/// The repository cannot be read, or a chunk cannot be removed.
pub fn collect_garbage(location: &dyn Store, grace: Duration) -> io::Result<Freed> {
    let listed = listed(location)?;
    let mut freed = Freed::default();
    let now = SystemTime::now();
    for object in location.list(DIR)? {
        let Some(id) = object
            .key
            .strip_prefix(DIR)
            .and_then(|rest| rest.strip_prefix('/'))
            .and_then(|name| match name.rsplit_once('.')? {
                (id, "json") => Some(id),
                // What a write that a crash stopped leaves; no list names it.
                (_, "tmp") => Some(name),
                _ => None,
            })
        else {
            continue;
        };
        let age = now.duration_since(object.modified).unwrap_or_default();
        if !listed.contains(id) && age >= grace {
            location.remove(&object.key)?;
            freed.blobs += 1;
            freed.bytes += object.size;
        }
    }
    Ok(freed)
}

/// Every chunk id a shard of a snapshot in `location` lists.
fn listed(location: &dyn Store) -> io::Result<HashSet<String>> {
    let mut ids = HashSet::new();
    for snapshot in location.children("")? {
        if snapshot.starts_with('_') {
            continue;
        }
        let indices = format!("{snapshot}/indices");
        for index in location.children(&indices)? {
            for object in location.list(&format!("{indices}/{index}"))? {
                if object.key.ends_with(LIST)
                    && let Some(bytes) = location.read(&object.key)?
                {
                    let list: List = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                    ids.extend(list.blobs().iter().cloned());
                }
            }
        }
    }
    Ok(ids)
}

/// Stores `chunk` under its id, unless it is there already in full; then it is marked as just used, so a cleanup
/// running meanwhile keeps it. Returns its id, and whether it was new.
fn store(location: &dyn Store, chunk: &[u8]) -> io::Result<(String, bool)> {
    let id = location.chunk_id(chunk)?;
    let key = key(&id)?;
    let whole = u64::try_from(chunk.len()).ok();
    let new = location.size(&key)? != whole || !location.touch(&key)?;
    if new {
        location.write(&key, chunk)?;
    }
    Ok((id, new))
}

/// The id of `chunk` in a repository that is not encrypted: its SHA-256.
pub(super) fn hash(chunk: &[u8]) -> String {
    hex(&Sha256::digest(chunk))
}

/// `bytes` in hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let digits = String::with_capacity(2 * bytes.len());
    bytes.iter().fold(digits, |mut id, byte| {
        let _ = write!(id, "{byte:02x}");
        id
    })
}

/// The key of chunk `id`, which must look like a hash.
fn key(id: &str) -> io::Result<String> {
    if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(format!("{DIR}/{id}.json"))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("not a chunk id: {id}"),
        ))
    }
}

/// A chunk a list names that the repository does not hold.
fn missing(id: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("chunk {id} is missing"))
}

/// A chunk whose content is not what its id says.
fn damaged(id: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("chunk {id} is damaged: its content does not match its hash"),
    )
}

/// The 64-bit FNV-1a hash of `bytes`: cheap, and the same on every platform.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests;
