//! What searches read of a store, which they reach without its shard's lock: a write holds that lock while it syncs the
//! WAL, and a search does not wait for it (#329).

use std::{collections::HashMap, sync::Mutex};

use tantivy::{IndexReader, Searcher, index::SegmentId, schema::Field};

use super::{SchemaFields, Store};

/// The last commit of a store, whichever that is when it is asked.
pub struct View {
    /// Shared with the store, whose commits swap the searcher in it.
    reader: IndexReader,
    fields: SchemaFields,
    pub(super) seq_no: Field,
    /// The `_seq_no` of each segment's first document, read once per segment (#134).
    pub(super) first_seq_nos: Mutex<HashMap<SegmentId, u64>>,
}

impl View {
    /// A searcher on the last commit.
    #[must_use]
    pub fn searcher(&self) -> Searcher {
        self.reader.searcher()
    }

    /// The fields searches read.
    #[must_use]
    pub fn schema_fields(&self) -> SchemaFields {
        self.fields
    }
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View")
            .field("fields", &self.fields)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// The view of this store's commits, those to come included.
    #[must_use]
    pub fn view(&self) -> View {
        View {
            reader: self.reader.clone(),
            fields: self.schema_fields(),
            seq_no: self.seq_no,
            first_seq_nos: Mutex::default(),
        }
    }
}
