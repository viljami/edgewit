//! Bringing a shard back from its repositories (ADR 0142): its newest commit and the records logged since, written as
//! the files a shard opens. Every acknowledged write is in one or the other.

use std::{
    fs, io,
    io::Write as _,
    path::Path,
    time::{Duration, Instant},
};

use tantivy::directory::TerminatingWrite as _;

use super::{Segments, log::Log};
use crate::{
    atomic_file::sync_dir,
    mapping::Mappings,
    shard::{HISTORY_FILE, WAL_DIR},
    store::Store,
    wal::Wal,
};

/// A shard's tantivy index, which exists once a download has ended.
const INDEX: &str = "tantivy";
/// Where a download writes it.
const PARTIAL: &str = "partial";

/// What a download wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    pub files: usize,
    pub bytes: u64,
    pub commit_took: Duration,
    /// The bytes of the logged records.
    pub record_bytes: u64,
    pub records_took: Duration,
}

/// Writes the shard into `dir` for the primary of `term`, which ends the earlier terms first. Does nothing when `dir`
/// holds the shard, unless it is to be `replace`d; then it leaves no shard there when the repository has no commit. What an earlier download
/// left unfinished is removed first. `memory` is a writer's budget in bytes. Returns what it wrote.
///
/// # Errors
///
/// The repositories cannot be read, an object is missing or damaged, or `dir` cannot be written. The shard is then not
/// in `dir`: a caller must not take it for an empty one.
pub fn download(
    segments: &Segments,
    log: &Log,
    dir: &Path,
    memory: usize,
    (term, replace): (u64, bool),
) -> io::Result<Option<Brought>> {
    if !replace && (dir.join(INDEX).exists() || segments.latest()?.is_none()) {
        return Ok(None);
    }
    // The primary of an earlier term may still upload, so what is newest is read after its term ended.
    let started = Instant::now();
    log.fence(term)?;
    let Some(commit) = segments.latest()? else {
        return remove_shard(dir).map(|()| None);
    };
    let partial = dir.join(PARTIAL);
    remove(fs::remove_dir_all(&partial))?;
    let (mut store, _) = Store::open(&partial, memory, &Mappings::default())?;
    for file in &commit.files {
        let mut out = store.create_segment_file(&file.name)?;
        for part in 0.. {
            let Some(bytes) = segments.read(file, part)? else {
                break;
            };
            out.write_all(&bytes)?;
        }
        out.terminate()?;
    }
    store.install(&commit.point())?;
    drop(store);
    let (commit_took, started) = (started.elapsed(), Instant::now());
    let (records, record_bytes) = log.since(&commit)?;
    if segments.commits()?.last() != Some(&(commit.term, commit.seq_no)) {
        // Its log is trimmed after a new commit, so `records` may lack some.
        return Err(io::Error::other(
            "the shard's primary uploaded a commit meanwhile",
        ));
    }
    remove_shard(dir)?;
    if !records.is_empty() {
        Wal::open(&dir.join(WAL_DIR))?.0.append(&records)?;
    }
    fs::rename(&partial, dir.join(INDEX))?;
    sync_dir(dir)?;
    Ok(Some(Brought {
        files: commit.files.len(),
        bytes: commit.files.iter().map(|file| file.size).sum(),
        commit_took,
        record_bytes,
        records_took: started.elapsed(),
    }))
}

/// Removes the shard in `dir`, its history first: what a crash leaves of the others is then of no known term.
fn remove_shard(dir: &Path) -> io::Result<()> {
    remove(fs::remove_file(dir.join(HISTORY_FILE)))?;
    // Before the log: a shard without an index is downloaded again.
    remove(fs::remove_dir_all(dir.join(INDEX)))?;
    remove(fs::remove_dir_all(dir.join(WAL_DIR)))
}

/// The outcome of removing something that may not exist.
fn remove(removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}
