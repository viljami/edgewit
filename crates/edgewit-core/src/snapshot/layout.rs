//! A snapshot in a repository's store ([`super::store`], ADR 0068): `<snapshot>/snapshot.json` describes it, and
//! `<snapshot>/indices/<index>/<shard>.blobs.json` lists the chunks holding each shard's documents, one JSON
//! line each, shared with the repository's other snapshots ([`super::blobs`], ADR 0064). Snapshots taken before
//! 3.24.0 hold each shard's documents in `<shard>.json` instead, and are read as they are. Plain files, so a snapshot
//! can be copied, inspected and restored by any node that sees the directory.

use std::{
    collections::BTreeMap,
    io::{self, BufRead},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{blobs, store::Store, taker::Taker};
use crate::{
    catalog::IndexMeta,
    data_stream::Backing,
    error::{ErrorKind, IndexError},
    name::is_plain_dir,
    searchable,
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
    /// The user's `metadata` object, as the snapshot request gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Map<String, Value>>,
    pub start_time_in_millis: u64,
    pub end_time_in_millis: u64,
    pub shards_total: u64,
    pub shards_failed: u64,
    /// Set while the snapshot is being taken in the background (ADR 0066): its shards are still being written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_progress: bool,
    /// Who takes it (ADR 0171). Snapshots of older releases do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taker: Option<Taker>,
}

/// One index of a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub body: Value,
    pub shards: u32,
    /// The data stream it is a backing index of (ADR 0130). Snapshots of older releases have none, and those releases
    /// restore the index alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_stream: Option<Backing>,
}

impl Index {
    /// The entry of the index `meta`.
    #[must_use]
    pub fn of(meta: &IndexMeta) -> Self {
        Self {
            body: super::create_body(meta),
            shards: meta.settings.number_of_shards,
            data_stream: meta.data_stream.clone(),
        }
    }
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

/// The key of `name` in `snapshot`, or `None` when the snapshot's name is not a plain name.
fn snapshot_key(snapshot: &str, name: &str) -> Option<String> {
    is_plain_dir(snapshot).then(|| format!("{snapshot}/{name}"))
}

/// A shard's key with `extension`: `json` for the documents of an older snapshot, [`blobs::LIST`] for its chunks.
fn shard_key(snapshot: &str, index: &str, number: u32, extension: &str) -> io::Result<String> {
    snapshot_key(snapshot, &format!("{INDICES}/{index}/{number}.{extension}"))
        .filter(|_| is_plain_dir(index))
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
/// A document cannot be read, or a file not written.
pub fn write_shard(
    location: &dyn Store,
    snapshot: &str,
    index: &str,
    number: u32,
    records: impl IntoIterator<Item = io::Result<Record>>,
) -> io::Result<()> {
    let key = shard_key(snapshot, index, number, blobs::LIST)?;
    let list = blobs::write(location, records)?;
    let bytes = serde_json::to_vec(&list).map_err(io::Error::other)?;
    location.write(&key, &bytes)
}

/// Whether a shard's documents were written.
#[must_use]
pub fn has_shard(location: &dyn Store, snapshot: &str, index: &str, number: u32) -> bool {
    [blobs::LIST, "json"].iter().any(|extension| {
        shard_key(snapshot, index, number, extension)
            .and_then(|key| location.size(&key))
            .is_ok_and(|size| size.is_some())
    })
}

/// A shard's list of chunks, if it has one.
fn shard_list(
    location: &dyn Store,
    snapshot: &str,
    index: &str,
    number: u32,
) -> io::Result<Option<blobs::List>> {
    let key = shard_key(snapshot, index, number, blobs::LIST)?;
    let read = |bytes: Vec<u8>| {
        serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("the list of chunks {key} is damaged: {err}")))
    };
    location.read(&key)?.map(read).transpose()
}

/// One shard's documents.
///
/// # Errors
///
/// A file cannot be read or holds a line that is not a record.
pub fn read_shard(
    location: &dyn Store,
    snapshot: &str,
    index: &str,
    number: u32,
) -> io::Result<Vec<Record>> {
    if let Some(list) = shard_list(location, snapshot, index, number)? {
        return blobs::read(location, list.blobs());
    }
    let key = shard_key(snapshot, index, number, "json")?;
    let bytes = location
        .read(&key)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{key} is missing")))?;
    bytes
        .lines()
        .map(|line| serde_json::from_str(&line?).map_err(io::Error::other))
        .collect()
}

/// Gives `take` the documents of shard `number` of `index` in `snapshot`, `chunks` chunks at a time.
///
/// # Errors
///
/// Those of [`read_shard`], and of `take`.
pub fn read_in_parts<E: From<io::Error>>(
    location: &dyn Store,
    (snapshot, index, number): (&str, &str, u32),
    chunks: usize,
    mut take: impl FnMut(Vec<Record>) -> Result<(), E>,
) -> Result<(), E> {
    let Some(list) = shard_list(location, snapshot, index, number)? else {
        return take(read_shard(location, snapshot, index, number)?);
    };
    for part in list.blobs().chunks(chunks) {
        take(blobs::read(location, part)?)?;
    }
    Ok(())
}

/// What a shard of a snapshot holds, as `_snapshot/_status` reports it: what its snapshot added to the repository,
/// what it holds in all, and how long it took. `None` when the shard was not written.
///
/// # Errors
///
/// A file cannot be read.
pub fn shard_stats(
    location: &dyn Store,
    snapshot: &str,
    index: &str,
    number: u32,
) -> io::Result<Option<(blobs::Files, blobs::Files, u64)>> {
    match shard_list(location, snapshot, index, number)? {
        Some(blobs::List::Described {
            incremental,
            total,
            time_in_millis,
            ..
        }) => return Ok(Some((incremental, total, time_in_millis))),
        Some(blobs::List::Plain(ids)) => {
            let total = blobs::total(location, &ids)?;
            return Ok(Some((total, total, 0)));
        }
        None => {}
    }
    let size = location.size(&shard_key(snapshot, index, number, "json")?)?;
    Ok(size.map(|size_in_bytes| {
        let files = blobs::Files {
            file_count: 1,
            size_in_bytes,
        };
        (files, files, 0)
    }))
}

/// Copies a shard of snapshot `from` into snapshot `to` of the same repository: its list of chunks, which both then
/// share, or an older snapshot's documents. Nothing when the shard was not written.
///
/// # Errors
///
/// A file cannot be copied.
pub fn copy_shard(
    location: &dyn Store,
    from: &str,
    to: &str,
    index: &str,
    number: u32,
) -> io::Result<()> {
    for extension in [blobs::LIST, "json"] {
        if let Some(bytes) = location.read(&shard_key(from, index, number, extension)?)? {
            return location.write(&shard_key(to, index, number, extension)?, &bytes);
        }
    }
    Ok(())
}

/// Marks `info` as ended, with the shards that were not written counted as failed.
pub fn end(location: &dyn Store, info: &mut Info) {
    let missing: usize = info
        .indices
        .iter()
        .map(|(index, meta)| missing_shards(location, &info.snapshot, index, meta.shards).len())
        .sum();
    info.shards_failed = u64::try_from(missing).unwrap_or(u64::MAX);
    info.in_progress = false;
}

/// The shards of `index`, of `shards` in all, that `snapshot` does not hold.
#[must_use]
pub fn missing_shards(location: &dyn Store, snapshot: &str, index: &str, shards: u32) -> Vec<u32> {
    (0..shards)
        .filter(|number| !has_shard(location, snapshot, index, *number))
        .collect()
}

/// Whether `snapshot` exists in `location`.
#[must_use]
pub fn exists(location: &dyn Store, snapshot: &str) -> bool {
    snapshot_key(snapshot, INFO)
        .is_some_and(|key| location.size(&key).is_ok_and(|size| size.is_some()))
}

/// Writes `info`, which completes the snapshot.
///
/// # Errors
///
/// The file cannot be written.
pub fn write_info(location: &dyn Store, info: &Info) -> io::Result<()> {
    let key = snapshot_key(&info.snapshot, INFO)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a plain snapshot name"))?;
    let bytes = serde_json::to_vec_pretty(info).map_err(io::Error::other)?;
    location.write(&key, &bytes)
}

/// The snapshot `snapshot` of repository `repository`.
///
/// # Errors
///
/// `snapshot_missing_exception` when it does not exist, or its description cannot be read.
pub fn read_info(
    location: &dyn Store,
    repository: &str,
    snapshot: &str,
) -> Result<Info, IndexError> {
    let Some(key) = snapshot_key(snapshot, INFO) else {
        return Err(missing(repository, snapshot));
    };
    match location.read(&key)? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes).map_err(|err| {
            io::Error::other(format!(
                "[{repository}:{snapshot}] the snapshot's description {key} is damaged: {err}"
            ))
        })?),
        None => Err(missing(repository, snapshot)),
    }
}

/// Every snapshot in `location`, by start time.
///
/// # Errors
///
/// The repository or a description cannot be read.
pub fn list(location: &dyn Store, repository: &str) -> Result<Vec<Info>, IndexError> {
    let mut infos = Vec::new();
    for name in location.children("")? {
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
/// The description goes first, so a snapshot still being taken counts as deleted at once: its writer stops after
/// the index it is on and discards what it wrote meanwhile ([`discard`]). Files that writer adds while the rest is
/// removed can keep a directory from going (`DirectoryNotEmpty`); they are its to discard.
///
/// # Errors
///
/// `snapshot_missing_exception` when it does not exist, or the files cannot be removed.
pub fn delete(location: &dyn Store, repository: &str, snapshot: &str) -> Result<(), IndexError> {
    let Some(info) = snapshot_key(snapshot, INFO).filter(|_| exists(location, snapshot)) else {
        return Err(missing(repository, snapshot));
    };
    // A snapshot whose description is damaged can still be removed.
    let uuid = read_info(location, repository, snapshot).map(|info| info.uuid);
    location.remove(&info)?;
    let segments = uuid
        .ok()
        .filter(|uuid| is_plain_dir(uuid))
        .map(|uuid| format!("{}/{uuid}", searchable::DIR));
    for dir in segments.as_deref().into_iter().chain([snapshot]) {
        match location.remove_all(dir) {
            Err(err) if err.kind() == io::ErrorKind::DirectoryNotEmpty => {}
            other => other?,
        }
    }
    blobs::collect_garbage(location, blobs::GRACE)?;
    Ok(())
}

/// Keeps `bytes` as the global state file `name` of `snapshot` (ADR 0067).
///
/// # Errors
///
/// `name` or `snapshot` is not a plain name, or the file cannot be written.
pub fn write_global(
    location: &dyn Store,
    snapshot: &str,
    name: &str,
    bytes: &[u8],
) -> io::Result<()> {
    location.write(&global_key(snapshot, name)?, bytes)
}

/// The global state file `name` of `snapshot`, if the snapshot holds it.
///
/// # Errors
///
/// `name` or `snapshot` is not a plain name, or the file cannot be read.
pub fn read_global(
    location: &dyn Store,
    snapshot: &str,
    name: &str,
) -> io::Result<Option<Vec<u8>>> {
    location.read(&global_key(snapshot, name)?)
}

/// The key of `snapshot`'s global state file `name`, when both are plain names.
fn global_key(snapshot: &str, name: &str) -> io::Result<String> {
    snapshot_key(snapshot, &format!("{GLOBAL}/{name}"))
        .filter(|_| is_plain_dir(name))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a plain name"))
}

/// Removes what a snapshot deleted while it was being taken left behind: shards written after its description went.
///
/// # Errors
///
/// The files cannot be removed.
pub fn discard(location: &dyn Store, snapshot: &str) -> io::Result<()> {
    if is_plain_dir(snapshot) && !exists(location, snapshot) {
        location.remove_all(snapshot)?;
    }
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
