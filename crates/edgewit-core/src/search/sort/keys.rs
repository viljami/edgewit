//! The sort keys of a segment's documents, read from its columns.

use std::cell::RefCell;

use tantivy::{DocAddress, DocId, SegmentOrdinal, SegmentReader};

use super::{
    Key, SortField, SortKind,
    values::{self, One},
};
use crate::search::column::{Columns, points::Points};

/// The columns one segment needs for the field entries of a sort.
pub struct SegmentKeys {
    columns: Vec<Option<Columns>>,
    /// The places read so far, for each field sorted by distance.
    points: Vec<RefCell<Points>>,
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
                _ if field.picked.is_some() => Ok(None),
                _ => values::open(field, reader).map(Some),
            })
            .collect::<tantivy::Result<_>>()?;
        Ok(Self {
            points: fields.iter().map(|_| RefCell::default()).collect(),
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
            .zip(&self.columns)
            .zip(&self.points)
            .map(|((field, columns), points)| {
                key(
                    field,
                    (columns.as_ref(), points),
                    (self.ordinal, doc),
                    self.shard_base | global,
                    score,
                    index,
                )
            })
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
        let columns = self.columns.first().and_then(Option::as_ref);
        Some(key(
            field,
            (columns, self.points.first()?),
            (self.ordinal, doc),
            self.shard_base | global,
            score,
            index,
        ))
    }
}

/// The key of `doc` for `field`, read from its `columns`. `global` is the doc id across the shard, with the shard's
/// place among the targets in the high bits; `_doc` keeps only the low 32.
fn key(
    field: &SortField,
    (columns, points): (Option<&Columns>, &RefCell<Points>),
    (ordinal, doc): (SegmentOrdinal, DocId),
    global: u64,
    score: f32,
    index: &str,
) -> Key {
    let key = match (field.kind, columns) {
        (SortKind::Score, _) => Some(Key::Score(score)),
        (SortKind::Doc, _) => Some(Key::Doc(global & u64::from(u32::MAX))),
        (SortKind::ShardDoc, _) => Some(Key::Doc(global)),
        (SortKind::Index, _) => Some(Key::Index(index.to_owned())),
        (_, Some(columns)) => values::key(
            field,
            &One {
                columns,
                points,
                doc,
            },
        ),
        (_, None) => {
            let picked = field.picked.as_ref();
            picked.and_then(|picked| picked.of(DocAddress::new(ordinal, doc)))
        }
    };
    key.unwrap_or_else(|| field.missing.clone())
}
