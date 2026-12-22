//! What a shard keeps so a replica that fell behind gets only the operations it missed (ADR 0052): the deletes from
//! some `_seq_no` on, and the primary term its documents came from. Documents need no history: the index holds each
//! one with the `_seq_no` of its last write. Kept in `history.json` beside the WAL, saved at each commit.

use std::{fs, io, path::Path, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::wal::{Op, Record};

/// The file a shard keeps its history in.
pub const FILE: &str = "history.json";

/// The most deletes kept; older ones are forgotten and a copy that missed them is copied whole.
pub const MAX_DELETES: usize = 10_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    from: u64,
    term: u64,
    deletes: Vec<Record>,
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
        let stored = match fs::read(dir.join(FILE)) {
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
            dirty: false,
        })
    }

    /// Keeps `record` when it is a delete this history does not hold yet, forgetting the oldest beyond
    /// [`MAX_DELETES`].
    pub fn record(&mut self, record: &Record) {
        let newer = self
            .deletes
            .last()
            .is_none_or(|last| record.seq_no > last.seq_no);
        if record.op != Op::Delete || record.seq_no < self.from || !newer {
            return;
        }
        self.deletes.push(Record {
            source: None,
            ..record.clone()
        });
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

    /// Records, and saves, that the documents now come from a primary of `term`; 0 for no known one, as while the copy
    /// is under repair. An interrupted repair leaves it so, and the copy is then copied whole.
    ///
    /// # Errors
    ///
    /// Any I/O failure.
    pub fn set_term(&mut self, term: u64) -> io::Result<()> {
        if term != self.term {
            self.term = term;
            self.dirty = true;
        }
        self.save()
    }

    /// Starts again from `next_seq_no` with no deletes, for a copy that was just replaced whole.
    pub fn reset(&mut self, next_seq_no: u64, term: u64) {
        self.from = next_seq_no;
        self.term = term;
        self.deletes.clear();
        self.dirty = true;
    }

    /// The `_seq_no` from which every delete is kept.
    #[must_use]
    pub fn oldest(&self) -> u64 {
        self.from
    }

    /// The deletes with a `_seq_no` of `seq_no` or more, or `None` when some of them are no longer kept.
    #[must_use]
    pub fn deletes_since(&self, seq_no: u64) -> Option<Vec<Record>> {
        (seq_no >= self.from).then(|| {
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
        let stored = Stored {
            from: self.from,
            term: self.term,
            deletes: self.deletes.clone(),
        };
        let bytes = serde_json::to_vec(&stored).map_err(io::Error::other)?;
        crate::atomic_file::write(&self.dir, FILE, &bytes)?;
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
