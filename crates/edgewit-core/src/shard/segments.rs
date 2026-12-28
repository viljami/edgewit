//! A replica of an index with segment replication (ADR 0100). It keeps the primary's writes in its WAL, so it can
//! take over without losing any, but does not index them: at each refresh of the primary it copies the primary's new
//! segment files and makes the primary's commit its own. Taking over, it indexes the writes the last copied commit
//! did not hold.

use std::{
    io::{self, Write as _},
    time::{Instant, SystemTime},
};

use tantivy::directory::TerminatingWrite as _;

use crate::{
    remote::is_deletes,
    store::{CommitPoint, StoredDoc},
    wal::{Op, Record},
};

use super::{Inner, Shard};

mod mirror;

impl Shard {
    /// Makes this copy take its primary's segments (`true`, a replica of an index with segment replication) or index
    /// every write itself (`false`, a primary or a replica with document replication). A copy that stops following
    /// indexes the writes it held first, so a new primary searches every acknowledged write at its next refresh. One
    /// that starts to follow commits the writes it indexed first: it commits none later, and takes no segments before.
    ///
    /// # Errors
    ///
    /// Indexing the held writes, or committing the indexed ones, fails.
    pub fn follow(&self, follows: bool) -> io::Result<()> {
        let mut inner = self.lock();
        if inner.follows == follows {
            return Ok(());
        }
        if follows {
            inner.commit()?;
            inner.segments_of = None;
        }
        inner.follows = follows;
        if follows || inner.discarded {
            Ok(())
        } else {
            inner.settle()
        }
    }

    /// Whether this copy takes its primary's segments.
    #[must_use]
    pub fn follows(&self) -> bool {
        self.lock().follows
    }

    /// When this shard last committed or, when it did not since it was opened, was opened.
    pub(super) fn committed_at(&self) -> Option<SystemTime> {
        SystemTime::now().checked_sub(self.lock().last_refresh.elapsed())
    }

    /// This shard's last commit as its files, for a replica to copy.
    ///
    /// # Errors
    ///
    /// The commit's files cannot be read.
    pub fn commit_point(&self) -> io::Result<CommitPoint> {
        self.lock().store.commit_point()
    }

    /// `len` bytes from `offset` of segment file `name` of this shard's last commit.
    ///
    /// # Errors
    ///
    /// The last commit has no such file, or it cannot be read.
    pub fn read_segment_file(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        self.lock().store.read_segment_file(name, offset, len)
    }

    /// The files of `point`, a commit of the primary of `term`, that this copy lacks; `None` when it already holds as
    /// much as `point`, or must be repaired by that primary first.
    #[must_use]
    pub fn missing_files(&self, point: &CommitPoint, term: u64) -> Option<Vec<String>> {
        let mut inner = self.lock();
        if !inner.follows_to(point, term) {
            return None;
        }
        let mut missing = inner.store.missing_files(point);
        if inner.segments_of != Some(term) {
            let deletes = point.files.iter().map(|(name, _)| name);
            let held: Vec<_> = deletes
                .filter(|name| is_deletes(name) && !missing.contains(name))
                .cloned()
                .collect();
            missing.extend(held);
        }
        Some(missing)
    }

    /// Writes segment file `name`, copied from the primary, into this copy's index: `next` gives its bytes, a part at
    /// a time, then `None`.
    ///
    /// # Errors
    ///
    /// `name` is not a segment file name, `next` fails, or the file cannot be written.
    pub fn copy_segment_file(
        &self,
        name: &str,
        mut next: impl FnMut() -> io::Result<Option<Vec<u8>>>,
    ) -> io::Result<()> {
        let mut file = self.lock_kept()?.store.create_segment_file(name)?;
        while let Some(part) = next()? {
            file.write_all(&part)?;
        }
        file.terminate()?;
        self.lock().store.copied(name);
        Ok(())
    }

    /// Makes `point`, a commit of the primary of `term` whose files are all here, this copy's: searches see it, and the
    /// WAL keeps only the writes it does not hold. Does nothing when this copy no longer follows, already holds as
    /// much, or must be repaired by that primary first (ADR 0128).
    ///
    /// # Errors
    ///
    /// The commit cannot be installed, or the WAL cannot be rewritten.
    pub fn install(&self, point: &CommitPoint, term: u64) -> io::Result<()> {
        let mut inner = self.lock_kept()?;
        if !inner.follows_to(point, term) {
            return Ok(());
        }
        if inner.is_new() {
            inner.history.begin(term)?;
        }
        if point.seq_no > inner.next_seq_no {
            let from = inner.next_seq_no;
            inner.history.awaits(from, point.seq_no);
        }
        // Before the commit: after a crash between the two, the deletes this copy does not know are not taken as known.
        inner.history.save()?;
        inner.store.install(point)?;
        inner.segments_of = Some(term);
        inner.pending.retain(|record| record.seq_no >= point.seq_no);
        inner.next_seq_no = inner.next_seq_no.max(point.seq_no);
        let pending = inner.pending.clone();
        inner.wal.keep_only(&pending)?;
        inner.live.clear();
        for record in &pending {
            inner.remember(record);
        }
        inner.last_refresh = Instant::now();
        Ok(())
    }
}

impl Inner {
    /// Whether this copy takes `point`, a commit of the primary of `term`.
    fn follows_to(&self, point: &CommitPoint, term: u64) -> bool {
        self.follows && point.seq_no > self.store.committed() && self.is_of(term)
    }

    /// Keeps a write a following replica got from its primary: in the live map for real-time reads, not in the index.
    pub(super) fn hold(&mut self, record: &Record) {
        self.remember(record);
        if record.op == Op::Delete {
            self.history.record(record);
            self.tombstones
                .insert(record.id.clone(), (record.version, Instant::now()));
        }
        self.pending.push(record.clone());
    }

    /// Puts `record` in the live map.
    fn remember(&mut self, record: &Record) {
        let doc = match (&record.op, &record.source) {
            (Op::Index, Some(source)) => Some(StoredDoc {
                source: source.clone(),
                version: record.version,
                seq_no: record.seq_no,
                routing: record.routing.clone(),
            }),
            _ => None,
        };
        self.live.insert(record.id.clone(), doc);
    }

    /// Indexes the writes held while following.
    pub(super) fn settle(&mut self) -> io::Result<()> {
        for record in std::mem::take(&mut self.pending) {
            self.apply(&record)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
