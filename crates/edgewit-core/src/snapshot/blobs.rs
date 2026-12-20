//! Incremental snapshots (ADR 0064): a shard's documents are stored as chunks shared by every snapshot of the
//! repository, in `<location>/_blobs/<sha256>.json`, and each snapshot lists the chunks of each shard. A chunk ends
//! after a document whose line hashes to a boundary, so a change to a few documents changes only the chunks that hold
//! them, and a snapshot after it writes only those. A chunk no snapshot lists any more is removed when a snapshot is
//! deleted, or by `_cleanup`.

use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::wal::Record;

/// The directory of the chunks, in the repository's location. Snapshot names may not start with `_`.
pub const DIR: &str = "_blobs";

/// The extension of a shard's list of chunks.
pub const LIST: &str = "blobs.json";

/// A chunk ends after a line whose hash has these low bits clear: about 1,024 documents a chunk.
const BOUNDARY: u64 = (1 << 10) - 1;

/// A chunk ends before it grows past this many bytes, however its lines hash.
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

/// Writes `records` as chunks into `location`, only those the repository does not hold yet. Returns the shard's list.
///
/// # Errors
///
/// A chunk cannot be written.
pub fn write(location: &Path, records: &[Record]) -> io::Result<List> {
    let started = std::time::Instant::now();
    let dir = location.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let (mut blobs, mut incremental, mut total) = (Vec::new(), Files::default(), Files::default());
    let mut chunk = Vec::new();
    let mut flush = |chunk: &mut Vec<u8>| -> io::Result<()> {
        let (id, new) = store(&dir, chunk)?;
        total.add(chunk.len());
        if new {
            incremental.add(chunk.len());
        }
        blobs.push(id);
        chunk.clear();
        Ok(())
    };
    for record in records {
        let start = chunk.len();
        serde_json::to_writer(&mut chunk, record)?;
        chunk.push(b'\n');
        if fnv(&chunk[start..]) & BOUNDARY == 0 || chunk.len() >= MAX_CHUNK {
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
pub fn total(location: &Path, ids: &[String]) -> io::Result<Files> {
    let mut files = Files::default();
    for id in ids {
        files.file_count += 1;
        files.size_in_bytes += std::fs::metadata(path(location, id)?)?.len();
    }
    Ok(files)
}

/// The records of the chunks `ids`, in order.
///
/// # Errors
///
/// A chunk is missing, cannot be read or holds a line that is not a record.
pub fn read(location: &Path, ids: &[String]) -> io::Result<Vec<Record>> {
    let mut records = Vec::new();
    for id in ids {
        let file = File::open(path(location, id)?)?;
        for line in BufReader::new(file).lines() {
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
pub fn collect_garbage(location: &Path, grace: Duration) -> io::Result<Freed> {
    let listed = listed(location)?;
    let mut freed = Freed::default();
    let entries = match std::fs::read_dir(location.join(DIR)) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(freed),
        Err(err) => return Err(err),
    };
    let now = SystemTime::now();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        let metadata = entry.metadata()?;
        let age = now.duration_since(metadata.modified()?).unwrap_or_default();
        if !listed.contains(id) && age >= grace {
            std::fs::remove_file(entry.path())?;
            freed.blobs += 1;
            freed.bytes += metadata.len();
        }
    }
    Ok(freed)
}

/// Every chunk id a shard of a snapshot in `location` lists.
fn listed(location: &Path) -> io::Result<HashSet<String>> {
    let mut ids = HashSet::new();
    for snapshot in dirs(location)? {
        if snapshot
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('_'))
        {
            continue;
        }
        for index in dirs(&snapshot.join("indices"))? {
            for entry in std::fs::read_dir(index)? {
                let path = entry?.path();
                if path.to_string_lossy().ends_with(LIST) {
                    let list: List =
                        serde_json::from_slice(&std::fs::read(path)?).map_err(io::Error::other)?;
                    ids.extend(list.blobs().iter().cloned());
                }
            }
        }
    }
    Ok(ids)
}

/// The directories in `dir`; none when it does not exist.
fn dirs(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Stores `chunk` under its hash, unless it is there already; then it is marked as just used, so a cleanup running
/// meanwhile keeps it. Returns its id, and whether it was new.
fn store(dir: &Path, chunk: &[u8]) -> io::Result<(String, bool)> {
    let id = Sha256::digest(chunk)
        .iter()
        .fold(String::with_capacity(64), |mut id, byte| {
            let _ = write!(id, "{byte:02x}");
            id
        });
    let name = format!("{id}.json");
    let new = match File::options().write(true).open(dir.join(&name)) {
        Ok(file) => {
            file.set_modified(SystemTime::now())?;
            false
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            crate::atomic_file::write(dir, &name, chunk)?;
            true
        }
        Err(err) => return Err(err),
    };
    Ok((id, new))
}

/// The file of chunk `id`, which must be a hash.
fn path(location: &Path, id: &str) -> io::Result<PathBuf> {
    if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(location.join(DIR).join(format!("{id}.json")))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("not a chunk id: {id}"),
        ))
    }
}

/// The 64-bit FNV-1a hash of `bytes`: cheap, and the same on every platform.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests;
