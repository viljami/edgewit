//! Writes on their way to the writer's thread, several at a time: to wake the thread for each document takes longer than
//! to index a small one.

use std::io;

use tantivy::{IndexWriter, TantivyDocument, indexer::UserOperation};

use super::{
    Store, StoredDoc, memory,
    queue::{self, Queued},
};
use crate::{
    fields::{self, Indexed},
    kept_order::{self, Place},
};

/// How many writes go to the thread together at most.
const OPERATIONS: usize = 128;
/// And how many bytes: the writer looks at its memory only between them.
const BYTES: usize = 256 * 1024;

/// Writes in the order they came.
#[derive(Default)]
pub(super) struct Ahead {
    operations: Vec<UserOperation<Queued>>,
    bytes: usize,
}

impl Ahead {
    /// Gives them to `writer`.
    pub fn send(&mut self, writer: &IndexWriter<Queued>) -> io::Result<()> {
        self.bytes = 0;
        let operations = std::mem::take(&mut self.operations);
        if operations.is_empty() {
            return Ok(());
        }
        writer.run(operations).map(drop).map_err(io::Error::other)
    }
}

impl Store {
    /// Replaces document `id` with `doc` in the next commit.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn put(
        &mut self,
        id: &str,
        doc: &StoredDoc,
        values: &[(String, Indexed)],
    ) -> io::Result<()> {
        self.remove(id)?;
        self.add(id, doc, values)
    }

    /// Adds document `id` in the next commit, without deleting an older one: for an id no document has (ADR 0083).
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn add(
        &mut self,
        id: &str,
        doc: &StoredDoc,
        values: &[(String, Indexed)],
    ) -> io::Result<()> {
        let mut document = TantivyDocument::new();
        document.add_text(self.id, id);
        document.add_bytes(self.source, doc.source.as_bytes());
        // The schema is fixed per index, so the routing is a second value of `_source` (ADR 0097): no rebuild.
        if let Some(routing) = &doc.routing {
            document.add_bytes(self.source, routing.as_bytes());
            let value = (
                fields::ROUTING.to_owned(),
                Indexed::Keyword(routing.clone()),
            );
            memory::add_values(&mut document, &self.schema_fields(), &[value]);
        }
        document.add_u64(self.version, doc.version);
        document.add_u64(self.seq_no, doc.seq_no);
        memory::add_values(&mut document, &self.schema_fields(), values);
        if let Some(field) = self.order {
            match kept_order::place(&self.kept, values) {
                Place::Number(place) => document.add_u64(field, place),
                Place::Bytes(place) => document.add_bytes(field, &place),
            }
        }
        let size = id.len() + doc.source.len() + queue::size(values);
        if self.queue.is_full(size, self.memory) {
            // It would wait for documents that the writer does not know of.
            self.send()?;
        }
        let queued = self.queue.enter(document, size, self.memory);
        self.write(UserOperation::Add(queued), size)
    }

    /// Removes document `id` in the next commit.
    ///
    /// # Errors
    ///
    /// When the writer cannot be created.
    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        let term = self.term(id);
        self.write(UserOperation::Delete(term), 0)
    }

    /// Leaves `operation`, of `size` bytes, to the writer.
    fn write(&mut self, operation: UserOperation<Queued>, size: usize) -> io::Result<()> {
        self.writer()?;
        self.ahead.operations.push(operation);
        self.ahead.bytes += size;
        if self.ahead.operations.len() >= OPERATIONS || self.ahead.bytes >= BYTES {
            return self.send();
        }
        Ok(())
    }

    /// Tells the writer of all writes so far.
    pub(super) fn send(&mut self) -> io::Result<()> {
        let mut ahead = std::mem::take(&mut self.ahead);
        ahead.send(self.writer()?)
    }
}
