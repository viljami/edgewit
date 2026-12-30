//! Documents in an index that lives in memory for one search (ADR 0117).

use std::io;

use tantivy::{
    Index, IndexReader, IndexSettings, ReloadPolicy, Searcher, TantivyDocument,
    directory::RamDirectory, indexer::SingleSegmentIndexWriter, schema::Schema, store::Compressor,
};

use super::{SchemaFields, columns, fields_value, objects, text, vectors};
use crate::fields::Indexed;

/// The least memory tantivy's writer takes.
const WRITER: usize = 15_000_000;

/// Adds `values` to `document`, as every index of Edgewit holds them.
pub(super) fn add_values(
    document: &mut TantivyDocument,
    schema: &SchemaFields,
    values: &[(String, Indexed)],
) {
    if let Some(object) = fields_value::json_object(values) {
        document.add_field_value(schema.fields, &object);
    }
    if let Some((text, norms)) = text::json_objects(values) {
        document.add_field_value(schema.text, &text);
        document.add_field_value(schema.norms, &norms);
    }
    if let Some(columns) = columns::json_object(values) {
        document.add_field_value(schema.norms, &columns);
    }
    if let Some(objects) = objects::json_object(values) {
        document.add_field_value(schema.norms, &objects);
    }
    if let Some(vectors) = vectors::json_object(values) {
        document.add_field_value(schema.norms, &vectors);
    }
}

/// An index without documents, and its fields.
#[must_use]
pub fn nothing() -> Option<(Searcher, SchemaFields)> {
    let memory = empty().ok()?;
    let fields = memory.schema();
    Some((memory.searcher().ok()?, fields))
}

/// An index to add documents to that belongs to no shard.
///
/// # Errors
///
/// Any tantivy failure.
pub fn empty() -> io::Result<Memory> {
    let (schema, [id, source, version, seq_no, fields, text, norms]) = super::schema::fixed();
    let fields = SchemaFields {
        id,
        source,
        fields,
        text,
        norms,
        version,
        seq_no,
    };
    Memory::new(&schema, fields)
}

/// An index in memory, of one segment, or none without documents: tantivy cannot look for terms in an empty segment.
pub struct Memory {
    writer: SingleSegmentIndexWriter,
    is_empty: bool,
    schema: SchemaFields,
}

impl Memory {
    /// An empty index with the `schema` of a shard, whose fields are `fields`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn new(schema: &Schema, fields: SchemaFields) -> io::Result<Self> {
        let writer = Index::builder()
            .schema(schema.clone())
            .settings(IndexSettings {
                docstore_compression: Compressor::None,
                ..IndexSettings::default()
            })
            .tokenizers(text::tokenizers())
            .single_segment_index_writer(RamDirectory::create(), WRITER)
            .map_err(io::Error::other)?;
        Ok(Self {
            writer,
            is_empty: true,
            schema: fields,
        })
    }

    /// The fields of its documents.
    #[must_use]
    pub const fn schema(&self) -> SchemaFields {
        self.schema
    }

    /// Adds a document after the others, with its `_id` and `_seq_no` when a query asks for them.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn add(
        &mut self,
        (id, seq_no): (Option<&str>, Option<u64>),
        values: &[(String, Indexed)],
    ) -> io::Result<()> {
        let mut document = TantivyDocument::new();
        if let Some(id) = id {
            document.add_text(self.schema.id, id);
        }
        if let Some(seq_no) = seq_no {
            document.add_u64(self.schema.seq_no, seq_no);
        }
        add_values(&mut document, &self.schema, values);
        self.is_empty = false;
        self.writer.add_document(document).map_err(io::Error::other)
    }

    /// Adds a document after the others, with its `_id` and its JSON.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn add_whole(
        &mut self,
        id: &str,
        source: &str,
        values: &[(String, Indexed)],
    ) -> io::Result<()> {
        let mut document = TantivyDocument::new();
        document.add_text(self.schema.id, id);
        document.add_bytes(self.schema.source, source.as_bytes());
        add_values(&mut document, &self.schema, values);
        self.is_empty = false;
        self.writer.add_document(document).map_err(io::Error::other)
    }

    /// The documents added, their doc ids in the order they came.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn searcher(self) -> io::Result<Searcher> {
        let mut index = self.writer.finalize().map_err(io::Error::other)?;
        if self.is_empty {
            let settings = IndexSettings::default();
            index = Index::create(RamDirectory::create(), index.schema(), settings)
                .map_err(io::Error::other)?;
        }
        let reader: IndexReader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(io::Error::other)?;
        Ok(reader.searcher())
    }
}
