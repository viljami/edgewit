//! The tantivy index of one index (ADR 0006): a fixed schema of `_id`, `_source`, `_version` and `_seq_no`, and
//! commits whose payload records the next `_seq_no`, so recovery knows which WAL records the commit covers.
//!
//! The writer exists only between the first write after a commit and that commit: a tantivy writer holds an
//! indexing thread and a merge pool, too much to keep for every idle index.

use std::{io, path::Path};

use serde::{Deserialize, Serialize};
use tantivy::{
    Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term,
    collector::DocSetCollector,
    directory::MmapDirectory,
    query::TermQuery,
    schema::{Field, IndexRecordOption, STORED, STRING, Schema, Value},
};

/// One document as stored: its source as the client sent it (or `_update` merged it), its version and `seq_no`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDoc {
    pub source: String,
    pub version: u64,
    pub seq_no: u64,
}

/// The commit payload.
#[derive(Serialize, Deserialize)]
struct Payload {
    next_seq_no: u64,
}

pub struct Store {
    index: Index,
    /// `None` until the first write after a commit.
    writer: Option<IndexWriter>,
    /// The writer's memory budget in bytes.
    memory: usize,
    reader: IndexReader,
    id: Field,
    source: Field,
    version: Field,
    seq_no: Field,
}

impl Store {
    /// Opens the tantivy index in `dir`, creating it if missing. Writes get a writer of `memory` bytes and one thread.
    /// Returns it with the next `_seq_no` its last commit recorded (0 without a commit).
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn open(dir: &Path, memory: usize) -> io::Result<(Self, u64)> {
        std::fs::create_dir_all(dir)?;
        let mut schema = Schema::builder();
        let id = schema.add_text_field("_id", STRING | STORED);
        let source = schema.add_bytes_field("_source", STORED);
        let version = schema.add_u64_field("_version", STORED);
        let seq_no = schema.add_u64_field("_seq_no", STORED);
        let directory = MmapDirectory::open(dir).map_err(io::Error::other)?;
        let index = Index::open_or_create(directory, schema.build()).map_err(io::Error::other)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(io::Error::other)?;
        let payload = index.load_metas().map_err(io::Error::other)?.payload;
        let next_seq_no = match payload {
            Some(payload) => {
                serde_json::from_str::<Payload>(&payload)
                    .map_err(io::Error::other)?
                    .next_seq_no
            }
            None => 0,
        };
        let store = Self {
            index,
            writer: None,
            memory,
            reader,
            id,
            source,
            version,
            seq_no,
        };
        Ok((store, next_seq_no))
    }

    /// The committed document `id`, if any.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn lookup(&self, id: &str) -> io::Result<Option<StoredDoc>> {
        let searcher = self.reader.searcher();
        let query = TermQuery::new(self.term(id), IndexRecordOption::Basic);
        let found = searcher
            .search(&query, &DocSetCollector)
            .map_err(io::Error::other)?;
        let Some(address) = found.into_iter().next() else {
            return Ok(None);
        };
        let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
        let source = doc
            .get_first(self.source)
            .and_then(|value| value.as_bytes())
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let version = doc.get_first(self.version).and_then(|value| value.as_u64());
        let seq_no = doc.get_first(self.seq_no).and_then(|value| value.as_u64());
        match (source, version, seq_no) {
            (Some(source), Some(version), Some(seq_no)) => Ok(Some(StoredDoc {
                source,
                version,
                seq_no,
            })),
            _ => Err(io::Error::other(format!(
                "document [{id}] is incomplete in tantivy"
            ))),
        }
    }

    /// Replaces document `id` with `doc` in the next commit.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn put(&mut self, id: &str, doc: &StoredDoc) -> io::Result<()> {
        let mut document = TantivyDocument::new();
        document.add_text(self.id, id);
        document.add_bytes(self.source, doc.source.as_bytes());
        document.add_u64(self.version, doc.version);
        document.add_u64(self.seq_no, doc.seq_no);
        let term = self.term(id);
        let writer = self.writer()?;
        writer.delete_term(term);
        writer
            .add_document(document)
            .map(drop)
            .map_err(io::Error::other)
    }

    /// Removes document `id` in the next commit.
    ///
    /// # Errors
    ///
    /// When the writer cannot be created.
    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        let term = self.term(id);
        self.writer()?.delete_term(term);
        Ok(())
    }

    /// Commits the writes since the last commit (tantivy fsyncs it) with `next_seq_no` as the payload, makes them
    /// visible to lookups and closes the writer. Without writes since the last commit it does nothing.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn commit(&mut self, next_seq_no: u64) -> io::Result<()> {
        let Some(mut writer) = self.writer.take() else {
            return Ok(());
        };
        let payload = serde_json::to_string(&Payload { next_seq_no }).map_err(io::Error::other)?;
        let mut prepared = writer.prepare_commit().map_err(io::Error::other)?;
        prepared.set_payload(&payload);
        prepared.commit().map_err(io::Error::other)?;
        writer.wait_merging_threads().map_err(io::Error::other)?;
        self.reader.reload().map_err(io::Error::other)
    }

    /// Whether a writer is open, that is whether there are writes since the last commit.
    #[must_use]
    pub fn has_writer(&self) -> bool {
        self.writer.is_some()
    }

    fn writer(&mut self) -> io::Result<&mut IndexWriter> {
        if self.writer.is_none() {
            let writer = self
                .index
                .writer_with_num_threads(1, self.memory)
                .map_err(io::Error::other)?;
            self.writer = Some(writer);
        }
        self.writer
            .as_mut()
            .ok_or_else(|| io::Error::other("tantivy writer missing"))
    }

    fn term(&self, id: &str) -> Term {
        Term::from_field_text(self.id, id)
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}
