//! What a write does to a shard under its lock: the current version of its document, its change to tantivy and the
//! live map, and the commit that covers it.

use std::{io, time::Instant};

use crate::{
    fields,
    store::StoredDoc,
    wal::{Op, Record},
};

use super::{GC_DELETES, Inner};

impl Inner {
    pub(super) fn current(&self, id: &str) -> io::Result<Option<StoredDoc>> {
        match self.live.get(id) {
            Some(doc) => Ok(doc.clone()),
            None => self.store.lookup(id),
        }
    }

    /// The version of a recent delete of `id`, if it is younger than [`GC_DELETES`].
    pub(super) fn tombstone(&mut self, id: &str) -> Option<u64> {
        self.tombstones
            .retain(|_, (_, deleted)| deleted.elapsed() < GC_DELETES);
        self.tombstones.get(id).map(|(version, _)| *version)
    }

    /// Applies an operation that is already in the WAL to tantivy and the live map.
    pub(super) fn apply(&mut self, record: &Record) -> io::Result<()> {
        self.apply_as(record, false)
    }

    /// [`Inner::apply`]; a `generated` id adds its document without deleting an older one first (ADR 0083).
    pub(super) fn apply_as(&mut self, record: &Record, generated: bool) -> io::Result<()> {
        match (&record.op, &record.source) {
            (Op::Index, Some(source)) => {
                let doc = StoredDoc {
                    source: source.clone(),
                    version: record.version,
                    seq_no: record.seq_no,
                    routing: record.routing.clone(),
                };
                let values = fields::indexed(&self.mappings, &record.id, source);
                let indexed = if generated {
                    self.store.add(&record.id, &doc, &values)
                } else {
                    self.store.put(&record.id, &doc, &values)
                };
                self.or_index_later(indexed);
                self.tombstones.remove(&record.id);
                self.live.insert(record.id.clone(), Some(doc));
            }
            (Op::Delete, _) => {
                let removed = self.store.remove(&record.id);
                self.or_index_later(removed);
                self.history.record(record);
                self.tombstones
                    .insert(record.id.clone(), (record.version, Instant::now()));
                self.live.insert(record.id.clone(), None);
            }
            (Op::Index, None) => {
                return Err(io::Error::other(format!(
                    "WAL record {} indexes [{}] without a source",
                    record.seq_no, record.id
                )));
            }
        }
        Ok(())
    }

    /// Commits tantivy with the next `seq_no` as payload, forgets the live map and deletes the WAL it covered (D5).
    /// Without writes since the last commit (an empty live map) there is nothing to do, nor on a replica that takes
    /// its primary's segments, nor on a discarded copy, whose files are no longer its own.
    pub(super) fn commit(&mut self) -> io::Result<()> {
        if self.live.is_empty() || self.follows || self.discarded {
            return Ok(());
        }
        self.settle()?;
        self.index_lost()?;
        self.store.commit(self.next_seq_no)?;
        self.history.save()?;
        self.live.clear();
        self.last_refresh = Instant::now();
        self.wal.truncate()
    }
}
