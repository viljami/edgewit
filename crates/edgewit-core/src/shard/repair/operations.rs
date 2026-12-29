//! The operations a copy of a shard is made of, for a replica or a snapshot (ADR 0475). They are listed at one moment, and
//! each document is read from its segment only when its turn comes, so a large shard is never in memory whole.

use std::{fmt, io};

use tantivy::{DocAddress, Searcher, TantivyDocument};

use crate::{
    shard::replica::index_record,
    store::{SchemaFields, Store},
    wal::Record,
};

/// Operations of a primary, oldest first, as they were when they were listed. Later writes change none of them: the
/// segments they are in stay readable as long as this is held.
#[derive(Clone)]
pub struct Operations {
    searcher: Searcher,
    fields: SchemaFields,
    /// Each with its `_seq_no`, which they are sorted by.
    listed: Vec<(u64, Held)>,
}

/// Where an operation is.
#[derive(Clone)]
enum Held {
    /// A document in a segment.
    Stored(DocAddress),
    /// A delete, or a document a copy is taken back to: there are few of them.
    Here(Box<Record>),
}

impl Operations {
    /// The committed documents of `store` last written at `from` or later.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub(in crate::shard) fn since(store: &mut Store, from: u64) -> io::Result<Self> {
        let searcher = store.searcher();
        let mut listed: Vec<(u64, Held)> = store
            .written_since(&searcher, from)?
            .into_iter()
            .map(|(seq_no, address)| (seq_no, Held::Stored(address)))
            .collect();
        listed.sort_by_key(|(seq_no, _)| *seq_no);
        Ok(Self {
            searcher,
            fields: store.schema_fields(),
            listed,
        })
    }

    /// Adds `records`, each at its `_seq_no`.
    pub(super) fn add(&mut self, records: Vec<Record>) {
        let records = records
            .into_iter()
            .map(|record| (record.seq_no, Held::Here(Box::new(record))));
        self.listed.extend(records);
        self.listed.sort_by_key(|(seq_no, _)| *seq_no);
    }

    /// How many there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.listed.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.listed.is_empty()
    }

    /// Reads them one by one, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = io::Result<Record>> + '_ {
        self.listed.iter().map(|(_, held)| self.read(held))
    }

    fn read(&self, held: &Held) -> io::Result<Record> {
        match held {
            Held::Here(record) => Ok(Record::clone(record)),
            Held::Stored(address) => {
                let doc: TantivyDocument = self.searcher.doc(*address).map_err(io::Error::other)?;
                let (id, doc) = self.fields.stored(&doc)?;
                Ok(index_record(id, doc))
            }
        }
    }
}

/// Only how many there are: their documents are not read for it.
impl fmt::Debug for Operations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Operations")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
