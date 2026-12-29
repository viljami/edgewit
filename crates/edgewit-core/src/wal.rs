//! The write-ahead log of one index (ADR 0006, spec §3 D1, D4, D5).
//!
//! A WAL is a directory of segments `<generation>.wal`. Each record is `len: u32 LE`, `crc32(payload): u32 LE`,
//! then `payload`, a JSON [`Record`]. [`Wal::append`] fsyncs before it returns, so a record it returned for survives
//! `kill -9` and power loss. The first record of each append is marked ([`FIRST`]).
//!
//! Reading stops at the first short or corrupt record. Without a later append behind it, it is the end of one that
//! never returned: [`Wal::open`] truncates the segment there and logs it. With one behind it, the disk damaged
//! acknowledged records, and [`Wal::open`] fails (ADR 0135).
//!
//! Under an unlocked `data_dir` each append is encrypted as one ([`sealed`], ADR 0160).

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::{
    atomic_file::{self, create_dir_all, sync_dir},
    vault::{self, Vault},
};
use depth::Depth;
use sealed::Log;

const SUFFIX: &str = ".wal";
const HEADER: usize = 8;

/// How the payload of an append's first record starts. Releases before this mark read it as a field they do not know.
const FIRST: &[u8] = br#"{"first":true,"#;

/// What an operation did to a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Index,
    Delete,
}

/// One acknowledged operation, as the WAL stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub seq_no: u64,
    pub op: Op,
    pub id: String,
    pub version: u64,
    /// The document as the client sent it (after `_update` merged it); `None` for a delete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The custom `routing` the document was indexed or deleted with (ADR 0097); `None` when its `_id` routes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<String>,
}

#[derive(Debug)]
pub struct Wal {
    dir: PathBuf,
    generation: u64,
    file: File,
    /// Bytes of whole records in the current segment.
    len: u64,
    /// Whether the current segment may hold more than its `len` bytes: a failed append's.
    torn: bool,
    /// Bytes in every segment, the current one included.
    total: u64,
    /// What the current segment is encrypted with, if it is.
    log: Option<Log>,
    depth: Arc<Depth>,
}

impl Wal {
    /// What it holds, for those who cannot wait until a write is done.
    #[must_use]
    pub fn depth(&self) -> &Arc<Depth> {
        &self.depth
    }

    /// Opens the WAL in `dir` (created if missing): reads every segment in order, truncating a torn tail, and starts
    /// a new segment after them. Returns the records found, oldest first.
    ///
    /// # Errors
    ///
    /// Any I/O failure, a record whose CRC matches but whose payload is not a [`Record`], or a damaged record with
    /// acknowledged ones behind it.
    pub fn open(dir: &Path) -> io::Result<(Self, Vec<Record>)> {
        create_dir_all(dir)?;
        let generations = generations(dir)?;
        let vault = vault::of(dir);
        let mut records = Vec::new();
        let mut total = 0;
        for &generation in &generations {
            let path = segment_path(dir, generation);
            total += read_segment(&path, vault.as_deref(), &mut records)?;
        }
        let next = generations.last().map_or(0, |last| last + 1);
        let file = create_segment(dir, next)?;
        let wal = Self {
            dir: dir.to_owned(),
            generation: next,
            file,
            len: 0,
            torn: false,
            total,
            log: vault.as_deref().map(Log::new).transpose()?,
            depth: Arc::default(),
        };
        wal.depth.is_now(&records, total);
        Ok((wal, records))
    }

    /// Appends `records` and fsyncs: once this returns `Ok`, they survive a crash (D1).
    ///
    /// # Errors
    ///
    /// When a record cannot be encoded, written or synced, such as on a full disk. What was written of `records` is cut
    /// off again, at the latest by the next append, which fails when it cannot: reading stops at a torn record, so
    /// nothing may be acknowledged after one.
    pub fn append(&mut self, records: &[Record]) -> io::Result<()> {
        let mut bytes = encode(records)?;
        if let Some(log) = &mut self.log {
            bytes = log.append(&bytes, self.len == 0)?;
        }
        if self.torn {
            self.cut()?;
        }
        if let Err(err) = self.write(&bytes) {
            self.torn = true;
            if let Err(err) = self.cut() {
                tracing::warn!(
                    "cannot cut a failed append off {}: {err}",
                    self.dir.display()
                );
            }
            return Err(err);
        }
        self.len += bytes.len() as u64;
        self.total += bytes.len() as u64;
        self.depth.grows(records, self.total);
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.file.sync_data()
    }

    /// Cuts the current segment back to its whole records.
    fn cut(&mut self) -> io::Result<()> {
        self.file.set_len(self.len)?;
        self.file.sync_all()?;
        self.torn = false;
        Ok(())
    }

    /// Bytes in every segment that is not yet deleted.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.total
    }

    /// Starts a new segment and deletes every older one. Call it only after a commit that covers every record
    /// appended so far has been fsynced (D5).
    ///
    /// # Errors
    ///
    /// When the new segment cannot be created or an old one cannot be removed.
    pub fn truncate(&mut self) -> io::Result<()> {
        self.keep_only(&[])
    }

    /// Starts a new segment that holds `records` and deletes every older one: a commit covers all others appended so
    /// far (D5). A crash leaves the old segments, the new one, or both, so `records` are always in one of them.
    ///
    /// # Errors
    ///
    /// When the new segment cannot be written, such as on a full disk: the old ones then stay in use. Or when an old
    /// one cannot be removed.
    pub fn keep_only(&mut self, records: &[Record]) -> io::Result<()> {
        let mut bytes = encode(records)?;
        let next = self.generation + 1;
        let mut log = vault::of(&self.dir).as_deref().map(Log::new).transpose()?;
        if let Some(log) = log.as_mut().filter(|_| !bytes.is_empty()) {
            bytes = log.append(&bytes, true)?;
        }
        if !bytes.is_empty() {
            let written = atomic_file::write_plain(&self.dir, &segment_name(next), &bytes);
            if written.is_err() {
                // Were it left, its records would be replayed after the newer ones appended to the old segment.
                let _ = fs::remove_file(segment_path(&self.dir, next));
            }
            written?;
        }
        self.file = create_segment(&self.dir, next)?;
        self.generation = next;
        self.log = log;
        self.len = bytes.len() as u64;
        self.torn = false;
        for generation in generations(&self.dir)? {
            if generation < next {
                fs::remove_file(segment_path(&self.dir, generation))?;
            }
        }
        self.total = self.len;
        self.depth.is_now(records, self.total);
        sync_dir(&self.dir)
    }
}

/// Whether the WAL in `dir` holds anything to read: a segment that is not empty. A missing `dir` holds nothing.
///
/// # Errors
///
/// Any I/O failure but a missing `dir`.
pub fn has_records(dir: &Path) -> io::Result<bool> {
    if !dir.exists() {
        return Ok(false);
    }
    for generation in generations(dir)? {
        if fs::metadata(segment_path(dir, generation))?.len() > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `records` as one append writes them.
fn encode(records: &[Record]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    for (place, record) in records.iter().enumerate() {
        let mut payload = serde_json::to_vec(record).map_err(io::Error::other)?;
        if place == 0 {
            payload.splice(..1, FIRST.iter().copied());
        }
        let len = u32::try_from(payload.len()).map_err(io::Error::other)?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&crc32fast::hash(&payload).to_le_bytes());
        out.extend_from_slice(&payload);
    }
    Ok(out)
}

/// Reads the records of one segment into `records` and returns the length kept. A short or corrupt record ends the
/// segment: the file is truncated there, unless a later append stands behind it.
fn read_segment(path: &Path, vault: Option<&Vault>, records: &mut Vec<Record>) -> io::Result<u64> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if sealed::is_sealed(&bytes, vault) {
        return sealed::read(path, vault, &file, bytes, records);
    }
    let mut offset = 0;
    while let Some((record, len)) = decode(&bytes[offset..])? {
        records.push(record);
        offset += len;
    }
    if offset < bytes.len() {
        if let Some(later) = later_append(&bytes, offset) {
            return Err(damaged(path, offset, later));
        }
        cut_tail(path, &file, offset, bytes.len())?;
    }
    Ok(offset as u64)
}

/// The error for a segment damaged at `offset`, with an append behind it at `later`.
fn damaged(path: &Path, offset: usize, later: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "the write-ahead log {} is damaged at offset {offset}, before acknowledged writes at offset {later}. Move \
             the file away to start without the writes in it; a snapshot or another copy may still have them",
            path.display()
        ),
    )
}

/// Cuts the segment `file` at `offset`, off an append that never returned.
fn cut_tail(path: &Path, file: &File, offset: usize, len: usize) -> io::Result<()> {
    tracing::warn!(
        "discarding a torn WAL tail: {} bytes at offset {offset} of {}",
        len - offset,
        path.display()
    );
    file.set_len(offset as u64)?;
    file.sync_all()
}

/// Where an append after the damaged record at `damaged` starts, if one does: it began only once the append before it
/// was on disk. Records cannot be faked by a document: JSON escapes the control characters a length holds.
fn later_append(bytes: &[u8], damaged: usize) -> Option<usize> {
    (damaged + 1..bytes.len()).find(|&start| {
        bytes[start..]
            .get(HEADER..)
            .is_some_and(|rest| rest.starts_with(FIRST))
            && payload(&bytes[start..]).is_some()
    })
}

/// The record at the start of `bytes` and its encoded length, or `None` when it is short or its CRC does not match.
fn decode(bytes: &[u8]) -> io::Result<Option<(Record, usize)>> {
    let Some(payload) = payload(bytes) else {
        return Ok(None);
    };
    let record = serde_json::from_slice(payload).map_err(io::Error::other)?;
    Ok(Some((record, HEADER + payload.len())))
}

/// The payload of the record at the start of `bytes`, or `None` when it is short or its CRC does not match.
fn payload(bytes: &[u8]) -> Option<&[u8]> {
    let (len, crc) = bytes.first_chunk::<HEADER>()?.split_at(4);
    let payload = bytes.get(HEADER..HEADER + u32_le(len) as usize)?;
    (crc32fast::hash(payload) == u32_le(crc)).then_some(payload)
}

fn u32_le(bytes: &[u8]) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(bytes);
    u32::from_le_bytes(word)
}

/// The generations of the segments in `dir`, ascending. Other files are ignored.
fn generations(dir: &Path) -> io::Result<Vec<u64>> {
    let mut generations = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let generation: Option<u64> = name
            .to_str()
            .and_then(|name| name.strip_suffix(SUFFIX))
            .and_then(|digits| digits.parse().ok());
        generations.extend(generation);
    }
    generations.sort_unstable();
    Ok(generations)
}

fn segment_path(dir: &Path, generation: u64) -> PathBuf {
    dir.join(segment_name(generation))
}

fn segment_name(generation: u64) -> String {
    format!("{generation:020}{SUFFIX}")
}

fn create_segment(dir: &Path, generation: u64) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(segment_path(dir, generation))?;
    sync_dir(dir)?;
    Ok(file)
}

pub mod depth;
pub(crate) mod sealed;

#[cfg(test)]
mod tests;
