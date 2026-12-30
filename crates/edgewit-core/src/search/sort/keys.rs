//! The sort keys of a segment's documents, read from its columns.

use std::cell::RefCell;

use tantivy::{DocAddress, DocId, SegmentOrdinal, SegmentReader};

use super::{
    Key, SortField, SortKind, script,
    values::{self, One},
};
use crate::search::{
    column::{Columns, points::Points},
    scripted::OnSegment,
};

/// The columns one segment needs for the field entries of a sort.
pub struct SegmentKeys {
    columns: Vec<Option<Columns>>,
    /// The places read so far, for each field sorted by distance.
    points: Vec<RefCell<Points>>,
    /// The scripts, for each field that sorts by one.
    scripts: Vec<Option<OnSegment>>,
    ordinal: SegmentOrdinal,
    /// What `_shard_doc` adds to a document's doc id in its shard: the shard's place among the targets, in the high
    /// 32 bits.
    shard_base: u64,
}

impl SegmentKeys {
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(
        fields: &[SortField],
        reader: &SegmentReader,
        ordinal: SegmentOrdinal,
    ) -> tantivy::Result<Self> {
        let columns = fields
            .iter()
            .map(|field| match field.kind {
                SortKind::Score | SortKind::Doc | SortKind::ShardDoc | SortKind::Index => Ok(None),
                _ if field.picked.is_some() || field.script.is_some() => Ok(None),
                _ => values::open(field, reader).map(Some),
            })
            .collect::<tantivy::Result<_>>()?;
        Ok(Self {
            points: fields.iter().map(|_| RefCell::default()).collect(),
            scripts: fields
                .iter()
                .map(|field| match (&field.script, &field.picked) {
                    (Some(script), None) => script.open(reader),
                    _ => None,
                })
                .collect(),
            columns,
            ordinal,
            shard_base: 0,
        })
    }

    /// These keys for a shard that is target `target` of the search, for `_shard_doc`.
    #[must_use]
    pub fn for_target(mut self, target: usize) -> Self {
        self.shard_base = u64::try_from(target).unwrap_or(u64::MAX) << 32;
        self
    }

    /// The keys of `doc`: `global` is its doc id across the shard, `index` the shard's index name.
    #[must_use]
    pub fn keys(
        &self,
        fields: &[SortField],
        doc: DocId,
        global: u64,
        score: f32,
        index: &str,
    ) -> Vec<Key> {
        fields
            .iter()
            .enumerate()
            .map(|(at, field)| self.key((at, field), doc, global, score, index))
            .collect()
    }

    /// The columns of the first field of the sort, when it reads any.
    #[must_use]
    pub fn first_columns(&self) -> Option<&Columns> {
        self.columns.first().and_then(Option::as_ref)
    }

    /// The key of `doc` for the first field of the sort alone, as [`keys`](Self::keys) gives it; `None` for no sort.
    #[must_use]
    pub fn first_key(
        &self,
        fields: &[SortField],
        doc: DocId,
        global: u64,
        score: f32,
        index: &str,
    ) -> Option<Key> {
        let field = fields.first()?;
        Some(self.key((0, field), doc, global, score, index))
    }

    /// The key of `doc` for the field that is `at` this place of the sort. `global` is the doc id across the shard; `_doc`
    /// keeps only its low 32 bits.
    fn key(
        &self,
        (at, field): (usize, &SortField),
        doc: DocId,
        global: u64,
        score: f32,
        index: &str,
    ) -> Key {
        let global = self.shard_base | global;
        let key = match field.kind {
            SortKind::Score => Some(Key::Score(score)),
            SortKind::Doc => Some(Key::Doc(global & u64::from(u32::MAX))),
            SortKind::ShardDoc => Some(Key::Doc(global)),
            SortKind::Index => Some(Key::Index(index.to_owned())),
            _ => match (&self.columns[at], &self.scripts[at], &field.picked) {
                (_, Some(script), _) => script::key(script, doc, score),
                (Some(columns), ..) => values::key(
                    field,
                    &One {
                        columns,
                        points: &self.points[at],
                        doc,
                    },
                ),
                (.., picked) => picked
                    .as_ref()
                    .and_then(|picked| picked.of(DocAddress::new(self.ordinal, doc))),
            },
        };
        key.unwrap_or_else(|| field.missing.clone())
    }
}
