//! The sort keys of a segment's documents, read from its columns.

use num_traits::AsPrimitive;
use tantivy::{DocId, SegmentReader};

use super::{Key, SortField, SortKind, best, mode, resolve::single};
use crate::search::{
    column::{Columns, Num},
    request::SortMode,
};

/// The columns one segment needs for the field entries of a sort.
pub struct SegmentKeys {
    columns: Vec<Option<Columns>>,
    /// What `_shard_doc` adds to a document's doc id in its shard: the shard's place among the targets, in the high
    /// 32 bits.
    shard_base: u64,
}

impl SegmentKeys {
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(fields: &[SortField], reader: &SegmentReader) -> tantivy::Result<Self> {
        let columns = fields
            .iter()
            .map(|field| match field.kind {
                SortKind::Score | SortKind::Doc | SortKind::ShardDoc | SortKind::Index => Ok(None),
                _ if !field.is_mapped => Ok(Some(Columns::default())),
                _ => {
                    let columns = Columns::open(reader, &field.spec.field)?;
                    Ok(Some(match &field.dates {
                        Some(dates) => columns.dates(dates.stored, dates.wanted)?,
                        None => columns,
                    }))
                }
            })
            .collect::<tantivy::Result<_>>()?;
        Ok(Self {
            columns,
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
            .map(|(field, columns)| {
                key(
                    field,
                    columns.as_ref(),
                    doc,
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
            columns,
            doc,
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
    columns: Option<&Columns>,
    doc: DocId,
    global: u64,
    score: f32,
    index: &str,
) -> Key {
    let mode = field.spec.mode.unwrap_or(best(field.spec.descending));
    let key = match (field.kind, columns) {
        (SortKind::Score, _) => Some(Key::Score(score)),
        (SortKind::Doc, _) => Some(Key::Doc(global & u64::from(u32::MAX))),
        (SortKind::ShardDoc, _) => Some(Key::Doc(global)),
        (SortKind::Index, _) => Some(Key::Index(index.to_owned())),
        (SortKind::Keyword | SortKind::Ip, Some(columns)) => {
            let texts = columns.texts(doc).into_iter();
            let pick = if mode == SortMode::Max {
                texts.max()
            } else {
                texts.min()
            };
            pick.map(|text| Key::Text(Some(text)))
        }
        (SortKind::Long, Some(columns)) => {
            mode::whole(numbers(columns, doc).map(long), mode).map(Key::Long)
        }
        (SortKind::Unsigned, Some(columns)) => {
            mode::unsigned(numbers(columns, doc).map(unsigned), mode).map(Key::Unsigned)
        }
        (SortKind::Int, Some(columns)) => {
            mode::whole(numbers(columns, doc).map(long), mode).map(|n| {
                let narrow: i32 = n.as_();
                Key::Long(narrow.into())
            })
        }
        (SortKind::Double, Some(columns)) => {
            mode::decimal(numbers(columns, doc).map(Num::as_f64), mode).map(Key::Double)
        }
        (SortKind::Float, Some(columns)) => {
            mode::decimal(numbers(columns, doc).map(Num::as_f64), mode)
                .map(|n| Key::Double(single(n)))
        }
        (_, None) => None,
    };
    key.unwrap_or_else(|| field.missing.clone())
}

fn numbers(columns: &Columns, doc: DocId) -> impl Iterator<Item = Num> + '_ {
    columns
        .numbers(doc)
        .chain(columns.bools(doc).map(|flag| Num::Int(i64::from(flag))))
}

/// A number read as a long, as Java casts it.
/// The value of an `unsigned_long`, which is never below 0.
fn unsigned(number: Num) -> u64 {
    match number {
        Num::Int(n) => n.as_(),
        Num::Big(n) => n,
        Num::Float(n) => n.as_(),
    }
}

fn long(number: Num) -> i64 {
    match number {
        Num::Int(n) => n,
        Num::Big(_) => i64::MAX,
        Num::Float(n) => n.as_(),
    }
}
