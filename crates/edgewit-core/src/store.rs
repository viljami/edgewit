//! The tantivy index of one index (ADR 0006, 0008): a fixed schema of `_id`, `_source`, `_version`, `_seq_no` and
//! `_fields`, and commits whose payload records the next `_seq_no`, so recovery knows which WAL records the commit
//! covers.
//!
//! `_fields` is one JSON field holding every mapped value by its dotted path (`crate::fields`): keywords indexed as
//! raw terms, and every value in a fast column for filtering and sorting. An index written before `_fields` existed
//! is rebuilt from its `_source` when it opens.
//!
//! The writer exists only between the first write after a commit and that commit: a tantivy writer holds an
//! indexing thread and a merge pool, too much to keep for every idle index.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};
use tantivy::{
    Index, IndexReader, IndexSettings, IndexWriter, ReloadPolicy, TantivyDocument, Term,
    collector::DocSetCollector,
    directory::MmapDirectory,
    query::TermQuery,
    schema::{
        Field, IndexRecordOption, JsonObjectOptions, OwnedValue, STORED, STRING, Schema,
        TextFieldIndexing, Value,
    },
};

use crate::{
    fields::{self, Indexed},
    mapping::Mappings,
};

/// The JSON field of mapped values.
pub const FIELDS: &str = "_fields";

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
    fields: Field,
}

impl Store {
    /// Opens the tantivy index in `dir`, creating it if missing. Writes get a writer of `memory` bytes and one thread.
    /// Returns it with the next `_seq_no` its last commit recorded (0 without a commit).
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn open(dir: &Path, memory: usize, mappings: &Mappings) -> io::Result<(Self, u64)> {
        let old = dir.with_extension("old");
        if old.exists() {
            // A rebuild was interrupted: start it again from the old index, which is still whole.
            if dir.exists() {
                fs::remove_dir_all(dir)?;
            }
        } else if dir.exists() && !Self::has_fields(dir)? {
            fs::rename(dir, &old)?;
        }
        let (mut store, next_seq_no) = Self::open_dir(dir, memory)?;
        if old.exists() {
            let (previous, committed) = Self::open_dir(&old, memory)?;
            tracing::info!("rebuilding {} with indexed fields", dir.display());
            for (id, doc) in previous.all()? {
                store.put(&id, &doc, &fields::extract(mappings, &doc.source))?;
            }
            store.commit_anyway(committed)?;
            drop(previous);
            fs::remove_dir_all(&old)?;
            return Ok((store, committed));
        }
        Ok((store, next_seq_no))
    }

    /// Whether the tantivy index in `dir` has the `_fields` field.
    fn has_fields(dir: &Path) -> io::Result<bool> {
        let directory = MmapDirectory::open(dir).map_err(io::Error::other)?;
        if !Index::exists(&directory).map_err(io::Error::other)? {
            return Ok(true);
        }
        let index = Index::open(directory).map_err(io::Error::other)?;
        Ok(index.schema().get_field(FIELDS).is_ok())
    }

    fn open_dir(dir: &Path, memory: usize) -> io::Result<(Self, u64)> {
        fs::create_dir_all(dir)?;
        let mut schema = Schema::builder();
        let id = schema.add_text_field("_id", STRING | STORED);
        let source = schema.add_bytes_field("_source", STORED);
        let version = schema.add_u64_field("_version", STORED);
        let seq_no = schema.add_u64_field("_seq_no", STORED);
        let options = JsonObjectOptions::default()
            .set_indexing_options(
                TextFieldIndexing::default()
                    .set_tokenizer("raw")
                    .set_index_option(IndexRecordOption::Basic),
            )
            .set_fast("raw")
            .set_expand_dots_enabled();
        let fields = schema.add_json_field(FIELDS, options);
        let directory = MmapDirectory::open(dir).map_err(io::Error::other)?;
        // An index being rebuilt predates `_fields`: it opens with its own schema, and only its stored fields are read.
        let index = if Index::exists(&directory).map_err(io::Error::other)? {
            Index::open(directory)
        } else {
            Index::create(directory, schema.build(), IndexSettings::default())
        }
        .map_err(io::Error::other)?;
        let fields = index.schema().get_field(FIELDS).unwrap_or(fields);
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
            fields,
        };
        Ok((store, next_seq_no))
    }

    /// Every committed document, by id.
    fn all(&self) -> io::Result<Vec<(String, StoredDoc)>> {
        let searcher = self.reader.searcher();
        let found = searcher
            .search(&tantivy::query::AllQuery, &DocSetCollector)
            .map_err(io::Error::other)?;
        let mut docs = Vec::with_capacity(found.len());
        for address in found {
            let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
            let id = doc
                .get_first(self.id)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned();
            docs.push((id, self.stored(&doc)?));
        }
        Ok(docs)
    }

    /// A searcher on the last commit.
    #[must_use]
    pub fn searcher(&self) -> tantivy::Searcher {
        self.reader.searcher()
    }

    /// The document fields of the schema: `_id`, `_source` and `_fields`.
    #[must_use]
    pub fn schema_fields(&self) -> (Field, Field, Field) {
        (self.id, self.source, self.fields)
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
        self.stored(&doc).map(Some)
    }

    /// The stored fields of a tantivy document.
    fn stored(&self, doc: &TantivyDocument) -> io::Result<StoredDoc> {
        let source = doc
            .get_first(self.source)
            .and_then(|value| value.as_bytes())
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let version = doc.get_first(self.version).and_then(|value| value.as_u64());
        let seq_no = doc.get_first(self.seq_no).and_then(|value| value.as_u64());
        match (source, version, seq_no) {
            (Some(source), Some(version), Some(seq_no)) => Ok(StoredDoc {
                source,
                version,
                seq_no,
            }),
            _ => Err(io::Error::other("a document is incomplete in tantivy")),
        }
    }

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
        let mut document = TantivyDocument::new();
        document.add_text(self.id, id);
        document.add_bytes(self.source, doc.source.as_bytes());
        document.add_u64(self.version, doc.version);
        document.add_u64(self.seq_no, doc.seq_no);
        if !values.is_empty() {
            document.add_field_value(self.fields, &json_object(values));
        }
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

    /// Commits even without writes since the last commit, so a rebuilt index records `next_seq_no`.
    fn commit_anyway(&mut self, next_seq_no: u64) -> io::Result<()> {
        self.writer()?;
        self.commit(next_seq_no)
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

/// The `_fields` value: one key per dotted path (expanded by tantivy), an array when a path has several values.
fn json_object(values: &[(String, Indexed)]) -> OwnedValue {
    let mut by_path: BTreeMap<&str, Vec<OwnedValue>> = BTreeMap::new();
    for (path, value) in values {
        let value = match value {
            Indexed::Keyword(text) => OwnedValue::Str(text.clone()),
            Indexed::Long(number) | Indexed::Date(number) => OwnedValue::I64(*number),
            Indexed::Double(number) => OwnedValue::F64(*number),
            Indexed::Bool(flag) => OwnedValue::Bool(*flag),
        };
        by_path.entry(path).or_default().push(value);
    }
    OwnedValue::Object(
        by_path
            .into_iter()
            .map(|(path, mut values)| {
                let value = if values.len() == 1 {
                    values.remove(0)
                } else {
                    OwnedValue::Array(values)
                };
                (path.to_owned(), value)
            })
            .collect(),
    )
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
