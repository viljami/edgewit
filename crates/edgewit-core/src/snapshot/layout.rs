//! A snapshot on disk: `<location>/<snapshot>/snapshot.json` describes it, and
//! `<location>/<snapshot>/indices/<index>/<shard>.blobs.json` lists the chunks holding each shard's documents, one JSON
//! line each, shared with the repository's other snapshots ([`super::blobs`], ADR 0064). Snapshots taken before
//! 3.24.0 hold each shard's documents in `<shard>.json` instead, and are read as they are. Plain files, so a snapshot
//! can be copied, inspected and restored by any node that sees the directory.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::blobs;
use crate::{
    error::{ErrorKind, IndexError},
    name::is_plain_dir,
    wal::Record,
};

const INFO: &str = "snapshot.json";
const INDICES: &str = "indices";
/// The directory of a snapshot's global state (ADR 0067).
const GLOBAL: &str = "global";

/// What `snapshot.json` holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub snapshot: String,
    pub uuid: String,
    /// Each index's create body (`settings`, `mappings`, `aliases`) and shard count.
    pub indices: BTreeMap<String, Index>,
    pub include_global_state: bool,
    pub start_time_in_millis: u64,
    pub end_time_in_millis: u64,
    pub shards_total: u64,
    pub shards_failed: u64,
    /// Set while the snapshot is being taken in the background (ADR 0066): its shards are still being written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_progress: bool,
}

/// One index of a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub body: Value,
    pub shards: u32,
}

impl Info {
    /// `IN_PROGRESS` while it is being taken, then `SUCCESS`, or `PARTIAL` when a shard is missing.
    #[must_use]
    pub fn state(&self) -> &'static str {
        if self.in_progress {
            "IN_PROGRESS"
        } else if self.shards_failed == 0 {
            "SUCCESS"
        } else {
            "PARTIAL"
        }
    }
}

/// `<location>/<snapshot>`, or `None` for a name that would leave `location`.
fn snapshot_dir(location: &Path, snapshot: &str) -> Option<PathBuf> {
    is_plain_dir(snapshot).then(|| location.join(snapshot))
}

/// A shard's file with `extension`: `json` for the documents of an older snapshot, [`blobs::LIST`] for its chunks.
fn shard_file(
    location: &Path,
    snapshot: &str,
    index: &str,
    number: u32,
    extension: &str,
) -> io::Result<PathBuf> {
    snapshot_dir(location, snapshot)
        .filter(|_| is_plain_dir(index))
        .map(|dir| {
            dir.join(INDICES)
                .join(index)
                .join(format!("{number}.{extension}"))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a plain snapshot or index name",
            )
        })
}

/// Writes one shard's documents: the chunks the repository does not hold yet, then the shard's list of them.
///
/// # Errors
///
/// A file cannot be written.
pub fn write_shard(
    location: &Path,
    snapshot: &str,
    index: &str,
    number: u32,
    records: &[Record],
) -> io::Result<()> {
    let path = shard_file(location, snapshot, index, number, blobs::LIST)?;
    let list = blobs::write(location, records)?;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no shard file"));
    };
    std::fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec(&list).map_err(io::Error::other)?;
    crate::atomic_file::write(dir, &name.to_string_lossy(), &bytes)
}

/// Whether a shard's documents were written.
#[must_use]
pub fn has_shard(location: &Path, snapshot: &str, index: &str, number: u32) -> bool {
    [blobs::LIST, "json"].iter().any(|extension| {
        shard_file(location, snapshot, index, number, extension).is_ok_and(|path| path.is_file())
    })
}

/// One shard's documents.
///
/// # Errors
///
/// A file cannot be read or holds a line that is not a record.
pub fn read_shard(
    location: &Path,
    snapshot: &str,
    index: &str,
    number: u32,
) -> io::Result<Vec<Record>> {
    let list = shard_file(location, snapshot, index, number, blobs::LIST)?;
    match std::fs::read(&list) {
        Ok(bytes) => {
            let list: blobs::List = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            return blobs::read(location, list.blobs());
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let file = File::open(shard_file(location, snapshot, index, number, "json")?)?;
    BufReader::new(file)
        .lines()
        .map(|line| serde_json::from_str(&line?).map_err(io::Error::other))
        .collect()
}

/// What a shard of a snapshot holds, as `_snapshot/_status` reports it: what its snapshot added to the repository,
/// what it holds in all, and how long it took. `None` when the shard was not written.
///
/// # Errors
///
/// A file cannot be read.
pub fn shard_stats(
    location: &Path,
    snapshot: &str,
    index: &str,
    number: u32,
) -> io::Result<Option<(blobs::Files, blobs::Files, u64)>> {
    let list = shard_file(location, snapshot, index, number, blobs::LIST)?;
    match std::fs::read(&list) {
        Ok(bytes) => {
            let list: blobs::List = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            return Ok(Some(match list {
                blobs::List::Described {
                    incremental,
                    total,
                    time_in_millis,
                    ..
                } => (incremental, total, time_in_millis),
                blobs::List::Plain(ids) => {
                    let total = blobs::total(location, &ids)?;
                    (total, total, 0)
                }
            }));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    match std::fs::metadata(shard_file(location, snapshot, index, number, "json")?) {
        Ok(metadata) => {
            let files = blobs::Files {
                file_count: 1,
                size_in_bytes: metadata.len(),
            };
            Ok(Some((files, files, 0)))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Copies a shard of snapshot `from` into snapshot `to` of the same repository: its list of chunks, which both then
/// share, or an older snapshot's documents. Nothing when the shard was not written.
///
/// # Errors
///
/// A file cannot be copied.
pub fn copy_shard(
    location: &Path,
    from: &str,
    to: &str,
    index: &str,
    number: u32,
) -> io::Result<()> {
    for extension in [blobs::LIST, "json"] {
        let source = shard_file(location, from, index, number, extension)?;
        if source.is_file() {
            let target = shard_file(location, to, index, number, extension)?;
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::copy(source, target)?;
            return Ok(());
        }
    }
    Ok(())
}

/// Whether `snapshot` exists in `location`.
#[must_use]
pub fn exists(location: &Path, snapshot: &str) -> bool {
    snapshot_dir(location, snapshot).is_some_and(|dir| dir.join(INFO).is_file())
}

/// Writes `info`, which completes the snapshot.
///
/// # Errors
///
/// The file cannot be written.
pub fn write_info(location: &Path, info: &Info) -> io::Result<()> {
    let dir = snapshot_dir(location, &info.snapshot)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a plain snapshot name"))?;
    std::fs::create_dir_all(&dir)?;
    let bytes = serde_json::to_vec_pretty(info).map_err(io::Error::other)?;
    crate::atomic_file::write(&dir, INFO, &bytes)
}

/// The snapshot `snapshot` of repository `repository`.
///
/// # Errors
///
/// `snapshot_missing_exception` when it does not exist, or its description cannot be read.
pub fn read_info(location: &Path, repository: &str, snapshot: &str) -> Result<Info, IndexError> {
    let Some(dir) = snapshot_dir(location, snapshot) else {
        return Err(missing(repository, snapshot));
    };
    match std::fs::read(dir.join(INFO)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).map_err(io::Error::other)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(missing(repository, snapshot)),
        Err(err) => Err(err.into()),
    }
}

/// Every complete snapshot in `location`, by name.
///
/// # Errors
///
/// The directory or a description cannot be read.
pub fn list(location: &Path, repository: &str) -> Result<Vec<Info>, IndexError> {
    let mut infos = Vec::new();
    let entries = match std::fs::read_dir(location) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(infos),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if exists(location, &name) {
            infos.push(read_info(location, repository, &name)?);
        }
    }
    infos.sort_by(|a, b| {
        a.start_time_in_millis
            .cmp(&b.start_time_in_millis)
            .then(a.snapshot.cmp(&b.snapshot))
    });
    Ok(infos)
}

/// Removes `snapshot`, then the chunks no other snapshot lists.
///
/// # Errors
///
/// `snapshot_missing_exception` when it does not exist, or the files cannot be removed.
pub fn delete(location: &Path, repository: &str, snapshot: &str) -> Result<(), IndexError> {
    let dir = snapshot_dir(location, snapshot).filter(|dir| dir.join(INFO).is_file());
    let Some(dir) = dir else {
        return Err(missing(repository, snapshot));
    };
    std::fs::remove_dir_all(dir)?;
    blobs::collect_garbage(location, blobs::GRACE)?;
    Ok(())
}

/// Keeps `bytes` as the global state file `name` of `snapshot` (ADR 0067).
///
/// # Errors
///
/// `name` or `snapshot` is not a plain name, or the file cannot be written.
pub fn write_global(location: &Path, snapshot: &str, name: &str, bytes: &[u8]) -> io::Result<()> {
    let dir = global_dir(location, snapshot, name)?;
    std::fs::create_dir_all(&dir)?;
    crate::atomic_file::write(&dir, name, bytes)
}

/// The global state file `name` of `snapshot`, if the snapshot holds it.
///
/// # Errors
///
/// `name` or `snapshot` is not a plain name, or the file cannot be read.
pub fn read_global(location: &Path, snapshot: &str, name: &str) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(global_dir(location, snapshot, name)?.join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// The directory of `snapshot`'s global state, when `snapshot` and the file `name` are plain names.
fn global_dir(location: &Path, snapshot: &str, name: &str) -> io::Result<PathBuf> {
    snapshot_dir(location, snapshot)
        .filter(|_| is_plain_dir(name))
        .map(|dir| dir.join(GLOBAL))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a plain name"))
}

/// Removes what a snapshot deleted while it was being taken left behind: shards written after its description went.
///
/// # Errors
///
/// The files cannot be removed.
pub fn discard(location: &Path, snapshot: &str) -> io::Result<()> {
    match snapshot_dir(location, snapshot).filter(|dir| !dir.join(INFO).exists()) {
        Some(dir) if dir.is_dir() => std::fs::remove_dir_all(dir),
        _ => Ok(()),
    }
}

/// `snapshot_missing_exception` for `repository:snapshot`.
#[must_use]
pub fn missing(repository: &str, snapshot: &str) -> IndexError {
    IndexError::of(
        ErrorKind::SnapshotMissingException,
        format!("[{repository}:{snapshot}] is missing"),
    )
}
