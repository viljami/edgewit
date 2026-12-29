//! Taking a replica back (ADR 0128): one that holds writes its new primary never got, which nobody was told are
//! there. The two agree on every operation below some `_seq_no`. The replica names the documents it wrote or deleted
//! from there on, and the primary answers how it holds each of them, so the replica loses its own writes and nothing
//! else.

use std::io;

use super::super::{Inner, Shard, history::MAX_DELETES, replica::index_record};
use super::Operations;
use crate::wal::{Op, Record};

impl Shard {
    /// The ids of the documents this copy wrote or deleted at `seq_no` or later. `None` when it no longer knows all
    /// of them, or when they are so many that a whole copy is as good.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn written_since(&self, seq_no: u64) -> io::Result<Option<Vec<String>>> {
        let mut inner = self.lock_kept()?;
        let Some(deletes) = inner.history.deletes_since(seq_no) else {
            return Ok(None);
        };
        // The writes since the last commit are only in the live map, on a copy that takes its primary's segments too.
        let recent: Vec<String> = inner
            .live
            .iter()
            .filter(|(_, doc)| doc.as_ref().is_some_and(|doc| doc.seq_no >= seq_no))
            .map(|(id, _)| id.clone())
            .collect();
        let written = Operations::since(&mut inner.store, seq_no)?;
        let mut ids: Vec<String> = written
            .iter()
            .map(|record| Ok(record?.id))
            .collect::<io::Result<_>>()?;
        ids.extend(recent);
        ids.extend(deletes.into_iter().map(|record| record.id));
        ids.sort_unstable();
        ids.dedup();
        Ok((ids.len() <= MAX_DELETES).then_some(ids))
    }
}

impl Inner {
    /// How this primary holds document `id`, which the copy it takes back wrote or deleted: a record that is older than
    /// where the two part, or, when there is no such document, a delete with `_seq_no` 0, which the copy's history leaves
    /// out ([`History::back`](super::super::history::History::back)).
    pub(super) fn held(&mut self, id: String) -> io::Result<Record> {
        if let Some(doc) = self.current(&id)? {
            return Ok(index_record(id, doc));
        }
        Ok(Record {
            seq_no: 0,
            op: Op::Delete,
            version: self.tombstone(&id).unwrap_or_default(),
            id,
            source: None,
            routing: None,
        })
    }
}
