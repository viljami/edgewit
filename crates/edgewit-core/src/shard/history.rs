//! What a shard keeps so a replica that fell behind gets only the operations it missed (ADR 0052): the deletes from
//! some `_seq_no` on, the primary term its documents came from, and where each primary term it lived through started
//! (ADR 0128). Documents need no history: the index holds each one with the `_seq_no` of its last write. Kept in
//! `history.json` beside the WAL, saved at each commit.

use std::{io, ops::Range, path::Path, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::wal::{Op, Record};

/// The file a shard keeps its history in.
pub const FILE: &str = "history.json";

/// The most deletes kept; older ones are forgotten and a copy that missed them is copied whole.
pub const MAX_DELETES: usize = 10_000;

/// The most term starts kept; a copy of an older term is copied whole.
pub const MAX_STARTS: usize = 64;

/// Where a primary term started: the next `_seq_no` of its primary when it took over. Every operation below it came
/// from the terms before, every one of the term's own is at or above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    pub term: u64,
    pub seq_no: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    from: u64,
    term: u64,
    deletes: Vec<Record>,
    /// Missing in the file of a release before ADR 0128, whose `term` a primary did not keep up to date.
    #[serde(default)]
    starts: Vec<Start>,
}

#[derive(Debug)]
pub struct History {
    dir: PathBuf,
    /// Every delete with a `_seq_no` from here on is in `deletes`.
    from: u64,
    /// The primary term of the documents: the term of the primary they were last written under; 0 when unknown, as
    /// for a copy under repair.
    term: u64,
    /// Delete records, in `_seq_no` order.
    deletes: Vec<Record>,
    /// The starts of the terms these documents came from, oldest first, the last one `term`'s. Empty when unknown.
    starts: Vec<Start>,
    /// The operations this copy got in its primary's segments before their records, which may be deletes.
    awaited: Range<u64>,
    dirty: bool,
}

impl History {
    /// The history saved in `dir`, or an empty one from `next_seq_no` when there is none or it cannot be read: a
    /// copy that fell behind is then copied whole.
    ///
    /// # Errors
    ///
    /// The file exists but cannot be read.
    pub fn load(dir: &Path, next_seq_no: u64) -> io::Result<Self> {
        let stored = match crate::atomic_file::read(&dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| Stored {
                from: next_seq_no,
                ..Stored::default()
            }),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Stored {
                from: next_seq_no,
                ..Stored::default()
            },
            Err(err) => return Err(err),
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            from: stored.from,
            term: stored.term,
            deletes: stored.deletes,
            starts: stored.starts,
            awaited: 0..0,
            dirty: false,
        })
    }

    /// Keeps `record` when it is a delete this history does not hold yet, in `_seq_no` order, forgetting the oldest
    /// beyond [`MAX_DELETES`].
    pub fn record(&mut self, record: &Record) {
        let at = self
            .deletes
            .partition_point(|kept| kept.seq_no < record.seq_no);
        let held = self
            .deletes
            .get(at)
            .is_some_and(|kept| kept.seq_no == record.seq_no);
        if record.op != Op::Delete || record.seq_no < self.from || held {
            return;
        }
        self.deletes.insert(
            at,
            Record {
                source: None,
                ..record.clone()
            },
        );
        if self.deletes.len() > MAX_DELETES {
            let forgotten = self.deletes.len() - MAX_DELETES;
            self.from = self.deletes[forgotten - 1].seq_no + 1;
            self.deletes.drain(..forgotten);
        }
        self.dirty = true;
    }

    /// The primary term the documents came from.
    #[must_use]
    pub fn term(&self) -> u64 {
        self.term
    }

    /// The starts of the terms the documents came from; empty when unknown.
    #[must_use]
    pub fn starts(&self) -> &[Start] {
        &self.starts
    }

    /// Records that this copy, whose next `_seq_no` is `next_seq_no`, is the primary of `term` from here on, and saves
    /// it: call it before the primary's first write or recovery in `term`.
    ///
    /// # Errors
    ///
    /// Any I/O failure.
    pub fn take_over(&mut self, term: u64, next_seq_no: u64) -> io::Result<()> {
        if self.starts.last().is_some_and(|last| last.term == term) {
            return Ok(());
        }
        self.starts.push(Start {
            term,
            seq_no: next_seq_no,
        });
        let forgotten = self.starts.len().saturating_sub(MAX_STARTS);
        self.starts.drain(..forgotten);
        self.term = term;
        self.dirty = true;
        self.save()
    }

    /// Records, and saves, that this copy, empty until now, gets every write of the primary of `term` from the first
    /// one on.
    ///
    /// # Errors
    ///
    /// Any I/O failure.
    pub fn begin(&mut self, term: u64) -> io::Result<()> {
        self.reset(0, term);
        self.starts.push(Start { term, seq_no: 0 });
        self.save()
    }

    /// Records that this copy now holds what the primary of `term`, with these `starts`, holds.
    pub fn follow(&mut self, term: u64, starts: Vec<Start>) {
        self.term = term;
        self.starts = starts;
        self.dirty = true;
    }

    /// Records, and saves, that the documents are of no known term until [`History::follow`]: the copy is under
    /// repair. An interrupted repair leaves it so, and the copy is then copied whole.
    ///
    /// # Errors
    ///
    /// Any I/O failure.
    pub fn unknown(&mut self) -> io::Result<()> {
        self.follow(0, Vec::new());
        self.save()
    }

    /// Forgets the deletes from `seq_no` on: the copy is taken back to there. The deletes that undo its own writes come
    /// with `_seq_no` 0 and are no operations of the shard, so none is kept from there.
    pub fn back(&mut self, seq_no: u64) {
        self.from = self.from.max(1);
        self.deletes
            .retain(|record| (1..seq_no).contains(&record.seq_no));
        self.dirty = true;
    }

    /// Up to which `_seq_no` a copy that holds every operation of `term` below `next_seq_no` agrees with this one,
    /// which holds every operation below `own`: where the next term started, when that is below. `None` for a term
    /// this copy did not live through.
    #[must_use]
    pub fn shared(&self, term: u64, next_seq_no: u64, own: u64) -> Option<u64> {
        let at = self.starts.iter().position(|start| start.term == term)?;
        let end = self.starts.get(at + 1).map_or(own, |next| next.seq_no);
        Some(next_seq_no.min(end))
    }

    /// Starts again from `next_seq_no` with no deletes, for a copy that was just replaced whole.
    pub fn reset(&mut self, next_seq_no: u64, term: u64) {
        self.from = next_seq_no;
        self.term = term;
        self.deletes.clear();
        self.starts.clear();
        self.awaited = 0..0;
        self.dirty = true;
    }

    /// Records that the copy, whose next `_seq_no` was `from`, got every operation below `to` in its primary's
    /// segments, which do not say what was deleted. Until each has [arrived](History::arrived), the deletes below `to`
    /// are not all known; saved like this, they are never known.
    pub fn awaits(&mut self, from: u64, to: u64) {
        if self.awaited.is_empty() {
            self.awaited = from..to;
        } else {
            self.awaited.end = self.awaited.end.max(to);
        }
        self.dirty = true;
    }

    /// Takes in the record of an operation the copy already holds from its primary's segments.
    pub fn arrived(&mut self, record: &Record) {
        if self.awaited.start == record.seq_no && !self.awaited.is_empty() {
            self.record(record);
            self.awaited.start += 1;
            self.dirty = true;
        }
    }

    /// The `_seq_no` from which every delete is kept.
    #[must_use]
    pub fn oldest(&self) -> u64 {
        if self.awaited.is_empty() {
            self.from
        } else {
            self.awaited.end
        }
    }

    /// The deletes with a `_seq_no` of `seq_no` or more, or `None` when some of them are no longer kept.
    #[must_use]
    pub fn deletes_since(&self, seq_no: u64) -> Option<Vec<Record>> {
        (seq_no >= self.oldest()).then(|| {
            self.deletes
                .iter()
                .filter(|record| record.seq_no >= seq_no)
                .cloned()
                .collect()
        })
    }

    /// Writes the history when it changed since the last save.
    ///
    /// # Errors
    ///
    /// Any I/O failure.
    pub fn save(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let from = self.oldest();
        let stored = Stored {
            from,
            term: self.term,
            deletes: self.deletes_since(from).unwrap_or_default(),
            starts: self.starts.clone(),
        };
        let bytes = serde_json::to_vec(&stored).map_err(io::Error::other)?;
        crate::atomic_file::write(&self.dir, FILE, &bytes)?;
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
