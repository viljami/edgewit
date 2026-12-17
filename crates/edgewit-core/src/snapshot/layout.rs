//! A snapshot on disk: `<location>/<snapshot>/snapshot.json` describes it, and each shard's documents are one JSON
//! line each in `<location>/<snapshot>/indices/<index>/<shard>.json`. Plain files, so a snapshot can be copied,
//! inspected and restored by any node that sees the directory.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    error::{ErrorKind, IndexError},
    wal::Record,
};

const INFO: &str = "snapshot.json";
const INDICES: &str = "indices";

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
}

/// One index of a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub body: Value,
    pub shards: u32,
}

impl Info {
    /// `SUCCESS`, or `PARTIAL` when a shard is missing.
    #[must_use]
    pub fn state(&self) -> &'static str {
        if self.shards_failed == 0 {
            "SUCCESS"
        } else {
            "PARTIAL"
        }
    }
}

/// Whether `name` is one plain directory name, so joining it stays inside its parent: no separator, `.` or `..`.
/// Names come from request paths, which decode `%2F`, so every path below is built through this check.
fn plain(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(['/', '\\'])
}

/// `<location>/<snapshot>`, or `None` for a name that would leave `location`.
fn snapshot_dir(location: &Path, snapshot: &str) -> Option<PathBuf> {
    plain(snapshot).then(|| location.join(snapshot))
}

fn shard_file(location: &Path, snapshot: &str, index: &str, number: u32) -> io::Result<PathBuf> {
    snapshot_dir(location, snapshot)
        .filter(|_| plain(index))
        .map(|dir| dir.join(INDICES).join(index).join(format!("{number}.json")))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a plain snapshot or index name",
            )
        })
}

/// Writes one shard's documents.
///
/// # Errors
///
/// The file cannot be written.
pub fn write_shard(
    location: &Path,
    snapshot: &str,
    index: &str,
    number: u32,
    records: &[Record],
) -> io::Result<()> {
    let path = shard_file(location, snapshot, index, number)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut out = BufWriter::new(File::create(&tmp)?);
    for record in records {
        serde_json::to_writer(&mut out, record)?;
        out.write_all(b"\n")?;
    }
    out.into_inner()
        .map_err(io::IntoInnerError::into_error)?
        .sync_all()?;
    std::fs::rename(tmp, path)
}

/// Whether a shard's documents were written.
#[must_use]
pub fn has_shard(location: &Path, snapshot: &str, index: &str, number: u32) -> bool {
    shard_file(location, snapshot, index, number).is_ok_and(|path| path.is_file())
}

/// One shard's documents.
///
/// # Errors
///
/// The file cannot be read or holds a line that is not a record.
pub fn read_shard(
    location: &Path,
    snapshot: &str,
    index: &str,
    number: u32,
) -> io::Result<Vec<Record>> {
    let file = File::open(shard_file(location, snapshot, index, number)?)?;
    BufReader::new(file)
        .lines()
        .map(|line| serde_json::from_str(&line?).map_err(io::Error::other))
        .collect()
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

/// Removes `snapshot` and its documents.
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
    Ok(())
}

/// `snapshot_missing_exception` for `repository:snapshot`.
#[must_use]
pub fn missing(repository: &str, snapshot: &str) -> IndexError {
    IndexError::of(
        ErrorKind::SnapshotMissingException,
        format!("[{repository}:{snapshot}] is missing"),
    )
}
