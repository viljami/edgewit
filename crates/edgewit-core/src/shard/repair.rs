//! Repairing a replica from its primary (ADR 0052, ADR 0128): with only the operations it lacks, or whole.
//!
//! Two copies agree up to where the shorter one ends when they followed the same primary. Each copy keeps where the
//! primary terms it lived through started, so a primary knows how far a copy of an older term agrees with it. One that
//! holds more than that is taken back to there first ([`take_back`]).
//!
//! A repair comes in parts. From the first to the last one the copy's documents are of no known term, on disk too, so
//! it takes no writes, and a repair that is interrupted starts again with a whole copy.

use std::{collections::HashSet, io};

use serde::{Deserialize, Serialize};

use crate::{error::IndexError, wal::Record};

use super::{Inner, Shard, history::Start};

mod operations;
mod take_back;

pub use operations::Operations;

/// What a copy holds: every operation below `next_seq_no`, of the primary of `term`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// 0 when unknown, as for a copy whose repair was interrupted.
    pub term: u64,
    pub next_seq_no: u64,
    /// The copy knows where its terms started, so a primary of a later term may catch it up. A release before ADR
    /// 0128 does not say so.
    #[serde(default)]
    pub known: bool,
}

/// Which part of which repair a primary's message is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repair {
    /// The same for every part of one repair, so a part of an earlier one that arrives late is refused.
    pub id: String,
    /// In the first part of a catch-up: what the copy said it holds. It is refused by a copy that no longer does.
    pub from: Option<Checkpoint>,
    /// The last part: the copy then holds what the primary holds.
    pub last: bool,
    /// In the last part: the primary's term starts, which the copy takes over. A primary of a release before ADR
    /// 0128 sends none.
    #[serde(default)]
    pub starts: Vec<Start>,
    /// In the first part for a copy that is taken back: up to which `_seq_no` it agrees with the primary.
    #[serde(default)]
    pub back: Option<u64>,
}

/// What a primary sends to a replica it repairs.
#[derive(Debug, Clone)]
pub struct Source {
    /// The term the primary holds the shard in.
    pub term: u64,
    pub starts: Vec<Start>,
    /// The `_seq_no` up to which the copy agrees with the primary, when it holds more and is taken back to there.
    /// Records older than that are how the primary holds the documents the copy wrote itself.
    pub back: Option<u64>,
    /// The operations to send, oldest first.
    pub records: Operations,
    /// The primary's next `_seq_no`.
    pub next_seq_no: u64,
}

impl Shard {
    /// Makes this copy ready to act as the primary: indexes the writes it held as a replica and, in a cluster, keeps
    /// where its term started. Returns the term.
    ///
    /// # Errors
    ///
    /// This copy is not the primary, or its files cannot be written.
    pub(super) fn lead(&self, inner: &mut Inner) -> Result<u64, IndexError> {
        inner.settle()?;
        if self.replication.is_none() {
            return Ok(self.primary_term());
        }
        let term = self.leads()?;
        inner.history.take_over(term, inner.next_seq_no)?;
        Ok(term)
    }

    /// What this copy holds.
    #[must_use]
    pub fn checkpoint(&self) -> Checkpoint {
        let inner = self.lock();
        Checkpoint {
            term: inner.history.term(),
            next_seq_no: inner.next_seq_no,
            known: !inner.history.starts().is_empty(),
        }
    }

    /// Every document of this primary, for a whole copy of it, listed now and read later. Commits first, so the copy covers every acknowledged
    /// write. Call it inside [`Shard::exclusive`].
    ///
    /// # Errors
    ///
    /// This copy is not the primary, or any tantivy or I/O failure.
    pub fn whole(&self) -> Result<Source, IndexError> {
        let term = self.lead(&mut *self.lock_kept()?)?;
        let (records, next_seq_no) = self.snapshot()?;
        Ok(Source {
            term,
            starts: self.lock().history.starts().to_vec(),
            back: None,
            records,
            next_seq_no,
        })
    }

    /// Up to which `_seq_no` a copy that holds `held` agrees with this primary, or `None` when that is not certain.
    fn agrees(&self, held: &Checkpoint) -> Result<Option<u64>, IndexError> {
        let mut inner = self.lock_kept()?;
        let term = self.lead(&mut inner)?;
        if held.term != term && !held.known {
            return Ok(None);
        }
        let shared = inner
            .history
            .shared(held.term, held.next_seq_no, inner.next_seq_no);
        // More than its own primary holds, or nothing in common: that copy starts over.
        Ok(shared.filter(|at| *at == held.next_seq_no || held.term != term && *at > 0))
    }

    /// Every operation a copy that holds `held` lacks: each document last written since, and each delete since. When
    /// it holds writes this primary never got, `written` answers which documents it wrote or deleted from a `_seq_no`
    /// on ([`Shard::written_since`]), and how this primary holds those comes first. `None` when it is not certain
    /// what the copy lacks. Commits first; call it inside [`Shard::exclusive`].
    ///
    /// # Errors
    ///
    /// This copy is not the primary, or any tantivy or I/O failure.
    pub fn lacks(
        &self,
        held: &Checkpoint,
        written: impl FnOnce(u64) -> Option<Vec<String>>,
    ) -> Result<Option<Source>, IndexError> {
        let Some(at) = self.agrees(held)? else {
            return Ok(None);
        };
        let back = (at < held.next_seq_no).then_some(at);
        // Asks another node, so not while holding the lock.
        let Some(undone) = back.map_or(Some(Vec::new()), written) else {
            return Ok(None);
        };
        let mut inner = self.lock_kept()?;
        let term = self.lead(&mut inner)?;
        let Some(deletes) = inner.history.deletes_since(at) else {
            return Ok(None);
        };
        inner.commit()?;
        let mut records = Operations::since(&mut inner.store, at)?;
        records.add(deletes);
        if !undone.is_empty() {
            let sent: HashSet<String> = records
                .iter()
                .map(|record| Ok(record?.id))
                .collect::<io::Result<_>>()?;
            let undone = undone
                .into_iter()
                .filter(|id| !sent.contains(id))
                .map(|id| inner.held(id))
                .collect::<io::Result<_>>()?;
            records.add(undone);
        }
        Ok(Some(Source {
            term,
            starts: inner.history.starts().to_vec(),
            back,
            records,
            next_seq_no: inner.next_seq_no,
        }))
    }

    /// Starts the whole copy `repair` belongs to in this copy, which is empty; [`Shard::restore`] takes its parts.
    pub fn start_over(&self, repair: &Repair) {
        self.lock().repair = Some(repair.id.clone());
    }

    /// Adds a part of a primary's [`Shard::whole`], of `term`, to this copy, which was empty before the first one.
    /// A primary of a release before ADR 0128 sends no `repair`: each of its parts counts as the last.
    ///
    /// # Errors
    ///
    /// The part belongs to another repair than the one under way, or the WAL or tantivy fails.
    pub fn restore(
        &self,
        records: &[Record],
        next_seq_no: u64,
        term: u64,
        repair: Option<Repair>,
    ) -> io::Result<()> {
        let mut inner = self.lock_kept()?;
        match &repair {
            Some(repair) => inner.under(repair)?,
            None if inner.repair.is_some() => return Err(other_repair()),
            None => {}
        }
        inner.take(records)?;
        inner.next_seq_no = next_seq_no;
        inner.history.reset(next_seq_no, 0);
        inner.finish(term, repair)
    }

    /// Applies a part of a primary's [`Shard::lacks`], of `term`, to this copy. `next_seq_no` comes with the last
    /// part: the copy then holds every operation below it.
    ///
    /// # Errors
    ///
    /// The part belongs to another repair than the one under way, this copy no longer holds what the primary caught it
    /// up from, or the WAL or tantivy fails.
    pub fn catch_up(
        &self,
        records: &[Record],
        next_seq_no: Option<u64>,
        term: u64,
        repair: Option<Repair>,
    ) -> io::Result<()> {
        let mut inner = self.lock_kept()?;
        if let Some(repair) = &repair {
            if let Some(from) = &repair.from {
                let next = inner.next_seq_no;
                // Writes of the primary's own term may have reached the copy since it said what it holds.
                let holds =
                    next == from.next_seq_no || from.term == term && next > from.next_seq_no;
                if inner.history.term() != from.term || !holds {
                    return Err(other_repair());
                }
                inner.repair = Some(repair.id.clone());
                inner.history.unknown()?;
            }
            inner.under(repair)?;
        } else if inner.history.term() != term {
            return Err(other_repair());
        }
        inner.settle()?;
        if let Some(at) = repair.as_ref().and_then(|repair| repair.back) {
            inner.history.back(at);
            inner.next_seq_no = at;
        }
        let next = inner.next_seq_no;
        inner.take(records)?;
        let reached = records.last().map_or(0, |record| record.seq_no + 1);
        inner.next_seq_no = next.max(next_seq_no.unwrap_or(reached));
        inner.finish(term, repair)
    }
}

impl Inner {
    /// Whether this copy never held anything, so it can start with any primary.
    pub(super) fn is_new(&self) -> bool {
        self.history.term() == 0 && self.next_seq_no == 0 && self.repair.is_none()
    }

    /// Whether this copy takes what the primary of `term` writes: it holds what that primary held before. Another one
    /// must be repaired first: a new primary may reuse the `_seq_no`s of the old one's last writes, and what a
    /// repair that was interrupted left is of no known term.
    pub(super) fn is_of(&self, term: u64) -> bool {
        self.history.term() == term && term != 0 || self.is_new()
    }

    /// Refuses a part of another repair than the one under way.
    fn under(&self, repair: &Repair) -> io::Result<()> {
        if self.repair.as_ref() == Some(&repair.id) {
            Ok(())
        } else {
            Err(other_repair())
        }
    }

    /// Writes and applies the records of a part.
    fn take(&mut self, records: &[Record]) -> io::Result<()> {
        if !records.is_empty() {
            self.wal.append(records)?;
        }
        for record in records {
            self.apply(record)?;
        }
        Ok(())
    }

    /// Commits a part; with the last one the copy is one of `term` again.
    fn finish(&mut self, term: u64, repair: Option<Repair>) -> io::Result<()> {
        self.index_lost()?;
        self.segments_of = None;
        self.store.commit_anyway(self.next_seq_no)?;
        match repair {
            None if self.history.term() != term => self.history.follow(term, Vec::new()),
            Some(Repair {
                last: true, starts, ..
            }) => {
                self.history.follow(term, starts);
                self.repair = None;
            }
            _ => {}
        }
        self.history.save()?;
        self.live.clear();
        self.wal.truncate()
    }
}

fn other_repair() -> io::Error {
    io::Error::other("this copy is not the one this repair started with")
}

#[cfg(test)]
mod tests;
