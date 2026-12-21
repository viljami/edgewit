//! The tantivy index of one index (ADR 0006, 0008): a fixed schema of `_id`, `_source`, `_version`, `_seq_no` and
//! `_fields`, and commits whose payload records the next `_seq_no`, so recovery knows which WAL records the commit
//! covers.
//!
//! `_fields` is one JSON field holding every mapped value by its dotted path (`crate::fields`): keywords indexed as
//! raw terms, and every value in a fast column for filtering and sorting. An index written before `_fields` existed
//! is rebuilt from its `_source` when it opens. `text` values go to `_text` and `_norms` (`text`, ADR 0011); an
//! index written before those existed is rebuilt the same way.
//!
//! The writer exists only between the first write after a commit and that commit: a tantivy writer holds an
//! indexing thread and a merge pool, too much to keep for every idle index.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    ops::Bound,
    path::Path,
};

use serde::{Deserialize, Serialize};
use tantivy::{
    Index, IndexReader, IndexSettings, IndexWriter, ReloadPolicy, TantivyDocument, Term,
    collector::{Count, DocSetCollector},
    directory::MmapDirectory,
    query::{BooleanQuery, Occur, Query, TermQuery},
    schema::{
        Field, IndexRecordOption, JsonObjectOptions, OwnedValue, STORED, Schema, TextFieldIndexing,
        TextOptions, Value,
    },
    store::{Compressor, ZstdCompressor},
};

use crate::{
    fields::{self, Indexed},
    mapping::Mappings,
    search::column::{ColumnQuery, Num, Test},
};

/// The JSON field of mapped values.
pub const FIELDS: &str = "_fields";

pub use text::{NORMS, TEXT};

/// The schema's fields that searches read.
#[derive(Debug, Clone, Copy)]
pub struct SchemaFields {
    pub id: Field,
    pub source: Field,
    /// `_fields`: keywords, numbers, dates and booleans.
    pub fields: Field,
    /// `_text`: analyzed `text` tokens with positions.
    pub text: Field,
    /// `_norms`: `text` lengths in tokens, as fast columns.
    pub norms: Field,
}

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
    text: Field,
    norms: Field,
    /// The `_seq_no` of each segment's first document, read once per segment (#134).
    first_seq_nos: HashMap<tantivy::index::SegmentId, u64>,
    /// The next `_seq_no` the last commit recorded: the searcher holds every operation below it (ADR 0074).
    committed: u64,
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

    /// Whether the tantivy index in `dir` has the `_fields`, `_text` and `_norms` fields.
    fn has_fields(dir: &Path) -> io::Result<bool> {
        let directory = MmapDirectory::open(dir).map_err(io::Error::other)?;
        if !Index::exists(&directory).map_err(io::Error::other)? {
            return Ok(true);
        }
        let index = Index::open(directory).map_err(io::Error::other)?;
        let schema = index.schema();
        Ok([FIELDS, TEXT, NORMS]
            .iter()
            .all(|name| schema.get_field(name).is_ok()))
    }

    fn open_dir(dir: &Path, memory: usize) -> io::Result<(Self, u64)> {
        fs::create_dir_all(dir)?;
        let mut schema = Schema::builder();
        // No field norms: `_id` is matched, never scored by length (ADR 0082).
        let id = schema.add_text_field(
            "_id",
            TextOptions::default()
                .set_indexing_options(
                    TextFieldIndexing::default()
                        .set_tokenizer("raw")
                        .set_fieldnorms(false)
                        .set_index_option(IndexRecordOption::Basic),
                )
                .set_stored(),
        );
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
        let text = schema.add_json_field(
            TEXT,
            JsonObjectOptions::default()
                .set_indexing_options(
                    TextFieldIndexing::default()
                        .set_tokenizer(text::TOKENIZER)
                        .set_index_option(IndexRecordOption::WithFreqsAndPositions),
                )
                .set_expand_dots_enabled(),
        );
        let norms = schema.add_json_field(
            NORMS,
            JsonObjectOptions::default()
                .set_fast("raw")
                .set_expand_dots_enabled(),
        );
        let directory = MmapDirectory::open(dir).map_err(io::Error::other)?;
        // An index being rebuilt predates `_fields`: it opens with its own schema, and only its stored fields are read.
        let index = if Index::exists(&directory).map_err(io::Error::other)? {
            Index::open(directory)
        } else {
            Index::create(directory, schema.build(), settings())
        }
        .map_err(io::Error::other)?;
        text::register(&index);
        let fields = index.schema().get_field(FIELDS).unwrap_or(fields);
        let text = index.schema().get_field(TEXT).unwrap_or(text);
        let norms = index.schema().get_field(NORMS).unwrap_or(norms);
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
            text,
            norms,
            first_seq_nos: HashMap::new(),
            committed: next_seq_no,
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

    /// The fields searches read.
    #[must_use]
    pub fn schema_fields(&self) -> SchemaFields {
        SchemaFields {
            id: self.id,
            source: self.source,
            fields: self.fields,
            text: self.text,
            norms: self.norms,
        }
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
        if let Some(object) = json_object(values) {
            document.add_field_value(self.fields, &object);
        }
        if let Some((text, norms)) = text::json_objects(values) {
            document.add_field_value(self.text, &text);
            document.add_field_value(self.norms, &norms);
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

    /// Deletes, in the next commit, every document whose values at `field` (a `_fields` date path) are all before
    /// `cutoff_ms` (ADR 0012). Returns how many there are; with none, no writer is opened, so nothing is committed.
    /// A segment left without documents is dropped at the commit, without a merge.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn expire(&mut self, field: &str, cutoff_ms: i64) -> io::Result<u64> {
        let column = |test| -> Box<dyn Query> {
            Box::new(ColumnQuery {
                root: FIELDS,
                path: field.to_owned(),
                test,
            })
        };
        let query = BooleanQuery::new(vec![
            (
                Occur::Must,
                column(Test::Between(
                    Bound::Unbounded,
                    Bound::Excluded(Num::Int(cutoff_ms)),
                )),
            ),
            (
                Occur::MustNot,
                column(Test::Between(
                    Bound::Included(Num::Int(cutoff_ms)),
                    Bound::Unbounded,
                )),
            ),
        ]);
        let expired = self
            .reader
            .searcher()
            .search(&query, &Count)
            .map_err(io::Error::other)?;
        if expired > 0 {
            self.writer()?
                .delete_query(Box::new(query))
                .map_err(io::Error::other)?;
        }
        Ok(expired as u64)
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
        self.committed = next_seq_no;
        self.reader.reload().map_err(io::Error::other)
    }

    /// The next `_seq_no` the last commit recorded.
    #[must_use]
    pub fn committed(&self) -> u64 {
        self.committed
    }

    /// Commits even without writes since the last commit, so a rebuilt index records `next_seq_no`.
    pub(crate) fn commit_anyway(&mut self, next_seq_no: u64) -> io::Result<()> {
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
            let writer: IndexWriter = self
                .index
                .writer_with_num_threads(1, self.memory)
                .map_err(io::Error::other)?;
            // A `kill -9` inside a commit can leave files its meta.json never named, such as delete files; the
            // replay of the same operations would write files of the same names, which tantivy refuses. Tantivy
            // collects them only after a commit, so collect them before the first write.
            writer
                .garbage_collect_files()
                .wait()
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

/// New indices' settings: the document store compressed with zstd in 16 KiB blocks, which keeps `_source` about a
/// third smaller than LZ4 and reads as fast (ADR 0082). An index made before keeps its own settings in its
/// `meta.json`, and every segment records its own compressor, so old and new segments read side by side.
fn settings() -> IndexSettings {
    IndexSettings {
        docstore_compression: Compressor::Zstd(ZstdCompressor {
            compression_level: Some(3),
        }),
        docstore_blocksize: 16_384,
        ..IndexSettings::default()
    }
}

/// The `_fields` value: one key per dotted path (expanded by tantivy), an array when a path has several values;
/// `None` without such values. `text` values go to [`text::json_objects`].
fn json_object(values: &[(String, Indexed)]) -> Option<OwnedValue> {
    let mut by_path: BTreeMap<&str, Vec<OwnedValue>> = BTreeMap::new();
    for (path, value) in values {
        let value = match value {
            Indexed::Keyword(text) => OwnedValue::Str(text.clone()),
            Indexed::Long(number) | Indexed::Date(number) => OwnedValue::I64(*number),
            Indexed::Double(number) => OwnedValue::F64(*number),
            Indexed::Bool(flag) => OwnedValue::Bool(*flag),
            Indexed::Text(..) => continue,
        };
        by_path.entry(path).or_default().push(value);
    }
    if by_path.is_empty() {
        return None;
    }
    Some(OwnedValue::Object(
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
    ))
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

mod export;
mod feed;
mod merge;
mod order;
#[cfg(test)]
mod tests;
mod text;
