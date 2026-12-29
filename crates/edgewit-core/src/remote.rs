//! A shard's segments in a repository (ADR 0142), so they outlive every node that holds the shard. After a commit the
//! primary uploads the segment files the repository lacks, a part at a time, then a [`Manifest`] that names them all;
//! a reader takes the newest manifest, so it never sees half an upload.
//!
//! Every key is under `<index uuid>/<shard>/segments/`: `data/<term>-<file>/<part>` and `commits/<term>-<seq_no>`.

pub mod download;
pub mod log;

use std::{
    collections::HashSet,
    io,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::{snapshot::store::Store, store::CommitPoint};

/// The bytes of a segment file in one object, so no node holds a whole file in memory.
pub(crate) const PART: u64 = 8 << 20;

/// How long a file stays after the newest commit stopped naming it. A primary that takes over may be about to name it.
const GRACE: Duration = Duration::from_secs(600);

/// A primary's last commit, to upload.
pub trait Commit {
    /// Its files.
    ///
    /// # Errors
    ///
    /// They cannot be read.
    fn point(&self) -> io::Result<CommitPoint>;

    /// `len` bytes from `offset` of its file `name`.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or a later commit merged it away.
    fn read(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>>;
}

/// Whether segment file `name` holds deletes. Another copy may give the same name to other deletes: tantivy names them by
/// the segment and the number of the last operation. Every other file has a random name.
pub(crate) fn is_deletes(name: &str) -> bool {
    let name = Path::new(name);
    name.extension().is_some_and(|extension| extension == "del")
}

/// A segment file in the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// The primary term that uploaded it.
    pub term: u64,
}

/// A commit in the repository: the primary term that made it and the next `_seq_no` it records.
pub type Seen = (u64, u64);

/// A commit in the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The primary term that made the commit.
    pub term: u64,
    /// The next `_seq_no` the commit records: it holds every operation below.
    pub seq_no: u64,
    /// The commit's `meta.json`.
    pub meta: String,
    pub files: Vec<File>,
    /// The files earlier commits named and this one does not, until they are removed.
    dropped: Vec<Dropped>,
}

impl Manifest {
    /// The commit as a copy takes it.
    pub(crate) fn point(&self) -> CommitPoint {
        let files = self.files.iter();
        CommitPoint {
            seq_no: self.seq_no,
            meta: self.meta.clone(),
            files: files.map(|file| (file.name.clone(), file.size)).collect(),
        }
    }
}

/// A file no longer named, and when that was, in epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Dropped {
    file: File,
    at: u64,
}

impl Dropped {
    /// Whether the file may go at `now`.
    fn is_due(&self, now: SystemTime) -> bool {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(self.at);
        now.duration_since(at).is_ok_and(|age| age >= GRACE)
    }
}

/// What an upload sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sent {
    pub files: u64,
    pub bytes: u64,
}

/// One shard's place in a repository.
#[derive(Debug, Clone)]
pub struct Segments {
    store: Arc<dyn Store>,
    base: String,
}

impl Segments {
    /// Shard `number` of index `uuid` in `store`.
    #[must_use]
    pub fn new(store: Arc<dyn Store>, uuid: &str, number: u32) -> Self {
        Self {
            store,
            base: format!("{uuid}/{number}/segments"),
        }
    }

    /// The newest commit: of the highest primary term, and of its commits the last.
    ///
    /// # Errors
    ///
    /// The repository cannot be read.
    pub fn latest(&self) -> io::Result<Option<Manifest>> {
        let Some(seen) = self.commits()?.pop() else {
            return Ok(None);
        };
        self.commit(seen)?.map(Some).ok_or_else(|| {
            let (term, seq_no) = seen;
            io::Error::other(format!("[{}] is gone", self.commit_key(term, seq_no)))
        })
    }

    /// Every commit that is there, oldest first.
    ///
    /// # Errors
    ///
    /// The repository cannot be read.
    pub fn all(&self) -> io::Result<Vec<Manifest>> {
        let commits = self.commits()?.into_iter();
        commits
            // One that a newer commit replaced meanwhile is left out.
            .filter_map(|seen| self.commit(seen).transpose())
            .collect()
    }

    fn commit(&self, (term, seq_no): Seen) -> io::Result<Option<Manifest>> {
        let bytes = self.store.read(&self.commit_key(term, seq_no))?;
        let read = |bytes: Vec<u8>| serde_json::from_slice(&bytes).map_err(io::Error::other);
        bytes.map(read).transpose()
    }

    /// Uploads the last commit of the primary of `term`: the files the repository lacks, then the manifest, which it
    /// returns with what it sent: `None` when the repository has the commit. Then removes what no commit has named for a while.
    ///
    /// # Errors
    ///
    /// The commit cannot be read, the repository cannot be written, or it holds a commit of a later primary.
    pub fn upload(&self, commit: &dyn Commit, term: u64) -> io::Result<(Manifest, Option<Sent>)> {
        self.upload_at(commit, term, SystemTime::now())
    }

    fn upload_at(
        &self,
        commit: &dyn Commit,
        term: u64,
        now: SystemTime,
    ) -> io::Result<(Manifest, Option<Sent>)> {
        let latest = self.latest()?;
        if let Some(latest) = latest.as_ref().filter(|latest| latest.term > term) {
            return Err(io::Error::other(format!(
                "primary term [{term}] is over: the repository holds a commit of [{}]",
                latest.term
            )));
        }
        let point = commit.point()?;
        let same = |latest: &mut Manifest| latest.term == term && latest.meta == point.meta;
        let mut latest = latest;
        if let Some(latest) = latest.take_if(same) {
            return Ok((latest, None));
        }
        let (named, dropped) =
            latest.map_or_else(Default::default, |latest| (latest.files, latest.dropped));
        let (due, mut dropped): (Vec<_>, Vec<_>) =
            dropped.into_iter().partition(|file| file.is_due(now));
        let mut sent = Sent::default();
        let mut files = Vec::with_capacity(point.files.len());
        for (name, size) in point.files {
            let mut stored = named
                .iter()
                .chain(dropped.iter().map(|dropped| &dropped.file));
            let again = |file: &&File| {
                file.name == name && file.size == size && (file.term == term || !is_deletes(&name))
            };
            let file = if let Some(file) = stored.find(again) {
                file.clone()
            } else {
                let file = File { name, size, term };
                self.upload_file(commit, &file)?;
                sent.files += 1;
                sent.bytes += size;
                file
            };
            files.push(file);
        }
        let at = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |age| u64::try_from(age.as_millis()).unwrap_or(u64::MAX));
        dropped.extend(named.into_iter().map(|file| Dropped { file, at }));
        dropped.retain(|dropped| !files.contains(&dropped.file));
        let manifest = Manifest {
            term,
            seq_no: point.seq_no,
            meta: point.meta,
            files,
            dropped,
        };
        let bytes = serde_json::to_vec(&manifest).map_err(io::Error::other)?;
        self.store
            .write(&self.commit_key(term, manifest.seq_no), &bytes)?;
        if let Err(err) = self.clean(&manifest, !due.is_empty(), now) {
            tracing::warn!("cannot remove old segments from [{}]: {err}", self.base);
        }
        Ok((manifest, Some(sent)))
    }

    /// Uploads `commit` as the only one, unless there is one. Of two nodes that do so at once, both leave their files, and
    /// the manifest of either names its own.
    ///
    /// # Errors
    ///
    /// The commit cannot be read, or the repository cannot be read or written.
    pub fn add_first(&self, commit: &dyn Commit) -> io::Result<()> {
        let point = commit.point()?;
        let mut files = Vec::with_capacity(point.files.len());
        for (name, size) in point.files {
            let file = File {
                name,
                size,
                term: 1,
            };
            self.upload_file(commit, &file)?;
            files.push(file);
        }
        if self.latest()?.is_some() {
            return Ok(());
        }
        let manifest = Manifest {
            term: 1,
            seq_no: point.seq_no,
            meta: point.meta,
            files,
            dropped: Vec::new(),
        };
        let bytes = serde_json::to_vec(&manifest).map_err(io::Error::other)?;
        self.store
            .write(&self.commit_key(1, manifest.seq_no), &bytes)
    }

    /// Part `part` of `file`, from 0; `None` after the last.
    ///
    /// # Errors
    ///
    /// The part cannot be read, is missing, or has another size than it was uploaded with.
    pub fn read(&self, file: &File, part: u64) -> io::Result<Option<Vec<u8>>> {
        let offset = part * PART;
        if offset >= file.size {
            return Ok(None);
        }
        let key = self.part_key(file, part);
        let bytes = self.store.read(&key)?;
        let len = PART.min(file.size - offset);
        bytes
            .filter(|bytes| bytes.len() as u64 == len)
            .map(Some)
            .ok_or_else(|| io::Error::other(format!("[{key}] is missing or damaged")))
    }

    /// Removes everything of this shard.
    ///
    /// # Errors
    ///
    /// The repository cannot be reached.
    pub fn remove(&self) -> io::Result<()> {
        self.store.remove_all(&self.base)
    }

    fn upload_file(&self, commit: &dyn Commit, file: &File) -> io::Result<()> {
        for part in 0..file.size.div_ceil(PART) {
            let offset = part * PART;
            let len = PART.min(file.size - offset);
            let bytes = commit.read(&file.name, offset, len)?;
            if bytes.len() as u64 != len {
                return Err(io::Error::other(format!("[{}] ended early", file.name)));
            }
            self.store.write(&self.part_key(file, part), &bytes)?;
        }
        Ok(())
    }

    /// Removes the commits before `newest` and, when `files` are due, every file it neither names nor dropped lately,
    /// those of an upload that failed included; nothing once a later primary has uploaded a commit.
    fn clean(&self, newest: &Manifest, files: bool, now: SystemTime) -> io::Result<()> {
        let commits = self.commits()?;
        if commits.last() != Some(&(newest.term, newest.seq_no)) {
            return Ok(());
        }
        for (term, seq_no) in commits.iter().rev().skip(1) {
            self.store.remove(&self.commit_key(*term, *seq_no))?;
        }
        if !files {
            return Ok(());
        }
        let dropped = newest.dropped.iter().map(|dropped| &dropped.file);
        let kept: HashSet<String> = newest
            .files
            .iter()
            .chain(dropped)
            .map(|file| self.file_key(file))
            .collect();
        for object in self.store.list(&format!("{}/data", self.base))? {
            let file = object.key.rsplit_once('/').map_or("", |(file, _)| file);
            let old = now
                .duration_since(object.modified)
                .is_ok_and(|age| age >= GRACE);
            if old && !kept.contains(file) {
                self.store.remove(&object.key)?;
            }
        }
        Ok(())
    }

    /// The term and `_seq_no` of each commit, oldest first.
    fn commits(&self) -> io::Result<Vec<(u64, u64)>> {
        let mut commits: Vec<(u64, u64)> = self
            .store
            .list(&format!("{}/commits", self.base))?
            .iter()
            .filter_map(|object| {
                let (term, seq_no) = object.key.rsplit_once('/')?.1.split_once('-')?;
                Some((term.parse().ok()?, seq_no.parse().ok()?))
            })
            .collect();
        commits.sort_unstable();
        Ok(commits)
    }

    fn commit_key(&self, term: u64, seq_no: u64) -> String {
        format!("{}/commits/{term}-{seq_no}", self.base)
    }

    fn file_key(&self, file: &File) -> String {
        format!("{}/data/{}-{}", self.base, file.term, file.name)
    }

    pub(crate) fn part_key(&self, file: &File, part: u64) -> String {
        format!("{}/{part}", self.file_key(file))
    }
}

#[cfg(test)]
mod tests;
