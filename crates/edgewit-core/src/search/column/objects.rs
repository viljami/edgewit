//! The columns of a segment's documents as those of their `nested` objects (ADR 0277): the objects of a field are
//! numbered through the segment, and each has its values, as if it were a document.

use std::{ops::Range, sync::Arc};

use tantivy::{
    DocId, SegmentReader,
    columnar::{Cardinality, ColumnIndex, ColumnarReader, ColumnarWriter, DynamicColumn},
};

use super::{Columns, NumColumn, kept::Kept};
use crate::{
    breaker,
    stop::Pace,
    store::{
        NORMS,
        objects::{COUNT, EACH},
    },
};

/// The name of the only column that is built to have its index.
const NAME: &str = "values";

/// The objects of one `nested` field in a segment, by the documents they are in, or by the objects of another field.
#[derive(Debug)]
pub struct Objects {
    /// The first object of each document, and after the last document's how many there are.
    starts: Vec<DocId>,
}

impl Objects {
    /// Those of the field at `path`; `None` when a document was indexed before their number was.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of(reader: &SegmentReader, path: &str) -> tantivy::Result<Option<Arc<Self>>> {
        static KEPT: Kept<Arc<Objects>> = Kept::new(8);
        if let Some(found) = KEPT.get(reader, path) {
            return Ok(Some(found));
        }
        let columns = Columns::open_in(reader, NORMS, &format!("{path}{COUNT}"))?;
        let counts = columns
            .only_i64()
            .filter(|column| column.get_cardinality() == Cardinality::Full);
        let Some(counts) = counts else {
            return Ok(None);
        };
        let mut starts = Vec::with_capacity(reader.max_doc() as usize + 1);
        let mut start: DocId = 0;
        starts.push(start);
        for count in counts.values.iter() {
            let next = DocId::try_from(count)
                .ok()
                .and_then(|n| start.checked_add(n));
            let Some(next) = next else {
                return Ok(None);
            };
            start = next;
            starts.push(start);
        }
        let bytes = starts.len() * size_of::<DocId>();
        breaker::grew(bytes);
        let objects = Arc::new(Self { starts });
        KEPT.keep(reader, path, Arc::clone(&objects), bytes);
        Ok(Some(objects))
    }

    /// Those of the last of `levels`, `nested` fields each in the one before, by the objects of the first that they are in
    /// (ADR 0281). `None` when a document was indexed before it told, or has some in none.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn between(reader: &SegmentReader, levels: &[&str]) -> tantivy::Result<Option<Arc<Self>>> {
        static KEPT: Kept<Arc<Objects>> = Kept::new(8);
        let key = levels.join("\u{1E}");
        if let Some(found) = KEPT.get(reader, &key) {
            return Ok(Some(found));
        }
        let mut starts: Option<Vec<DocId>> = None;
        for step in levels.windows(2) {
            let Some(next) = Self::step(reader, step[0], step[1])? else {
                return Ok(None);
            };
            starts = Some(match starts {
                None => next,
                Some(starts) => starts.iter().map(|start| next[*start as usize]).collect(),
            });
        }
        let Some(starts) = starts else {
            return Ok(None);
        };
        let bytes = starts.len() * size_of::<DocId>();
        breaker::grew(bytes);
        let objects = Arc::new(Self { starts });
        KEPT.keep(reader, &key, Arc::clone(&objects), bytes);
        Ok(Some(objects))
    }

    /// The first object at `inner` of each at `outer`, the `nested` field around it, and after the last one's how many
    /// there are.
    fn step(
        reader: &SegmentReader,
        outer: &str,
        inner: &str,
    ) -> tantivy::Result<Option<Vec<DocId>>> {
        let (Some(around), Some(inside)) = (Self::of(reader, outer)?, Self::of(reader, inner)?)
        else {
            return Ok(None);
        };
        let each = Columns::open_in(reader, NORMS, &format!("{inner}{EACH}"))?;
        let each = each.only_i64();
        let mut starts = Vec::with_capacity(around.starts.len());
        for doc in 0..reader.max_doc() {
            let (outer, inner) = (around.inside(doc), inside.inside(doc));
            let mut start = inner.start;
            if inner.is_empty() {
                starts.extend(outer.map(|_| start));
                continue;
            }
            for count in each.iter().flat_map(|each| each.values_for_doc(doc)) {
                starts.push(start);
                start = start.saturating_add(DocId::try_from(count).unwrap_or(DocId::MAX));
            }
            // Those in no object are not among the numbers.
            if start != inner.end {
                return Ok(None);
            }
        }
        starts.push(inside.count());
        Ok(Some(starts))
    }

    /// How many there are.
    #[must_use]
    pub fn count(&self) -> DocId {
        self.starts.last().copied().unwrap_or_default()
    }

    /// Those of `doc`.
    #[must_use]
    pub fn inside(&self, doc: DocId) -> Range<DocId> {
        let doc = doc as usize;
        self.starts[doc]..self.starts[doc + 1]
    }

    /// The most that a document has.
    #[must_use]
    pub fn most(&self) -> usize {
        let counts = self.starts.windows(2).map(|of| (of[1] - of[0]) as usize);
        counts.max().unwrap_or_default()
    }

    /// The document that `object` is in.
    #[must_use]
    pub fn document(&self, object: DocId) -> DocId {
        let after = self.starts.partition_point(|start| *start <= object);
        DocId::try_from(after - 1).unwrap_or_default()
    }

    /// The documents that `objects`, in order, are in: in order too, each once.
    #[must_use]
    pub fn around(&self, objects: &[DocId]) -> Vec<DocId> {
        let mut docs = Vec::new();
        let mut end = 0;
        for object in objects {
            if *object >= end {
                let doc = self.starts.partition_point(|start| start <= object) - 1;
                end = self.starts[doc + 1];
                docs.extend(DocId::try_from(doc));
            }
        }
        docs
    }

    /// `columns`, those of the field at `path` in the documents, as the objects have them. `None` when it is not known
    /// which values are whose.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn columns(
        &self,
        reader: &SegmentReader,
        path: &str,
        mut columns: Columns,
    ) -> tantivy::Result<Option<Columns>> {
        static KEPT: Kept<ColumnIndex> = Kept::new(8);
        if columns.is_empty() {
            return Ok(Some(columns));
        }
        if !columns.is_one() || columns.cover.is_some() {
            return Ok(None);
        }
        let Some(index) = columns.index() else {
            return Ok(None);
        };
        if let Some(found) = KEPT.get(reader, path) {
            *index = found;
            return Ok(Some(columns));
        }
        let Some((of_objects, bytes)) = self.index(reader, path, index)? else {
            return Ok(None);
        };
        KEPT.keep(reader, path, of_objects.clone(), bytes);
        *index = of_objects;
        Ok(Some(columns))
    }

    /// Which values each object has, given those that each document has, and how many bytes that takes.
    fn index(
        &self,
        reader: &SegmentReader,
        path: &str,
        held: &ColumnIndex,
    ) -> tantivy::Result<Option<(ColumnIndex, usize)>> {
        let each = Columns::open_in(reader, NORMS, &format!("{path}{EACH}"))?;
        let each = each.only_i64();
        let values = held.docid_range_to_rowids(0..reader.max_doc());
        if each.is_none() && values.len() == self.count() as usize {
            return Ok(Some((ColumnIndex::Full, 0)));
        }
        let mut writer = ColumnarWriter::default();
        let mut give = |object: DocId, count: usize| {
            for _ in 0..count {
                writer.record_bool(object, NAME, true);
            }
        };
        let mut pace = Pace::default();
        for doc in 0..reader.max_doc() {
            if pace.late() {
                return Ok(None);
            }
            let (objects, held) = (self.inside(doc), held.value_row_ids(doc).len());
            let counts = each.iter().flat_map(|each| each.values_for_doc(doc));
            let counts: Vec<usize> = counts.filter_map(|n| usize::try_from(n).ok()).collect();
            if counts.is_empty() && (held == 0 || held == objects.len()) {
                objects.take(held).for_each(|object| give(object, 1));
            } else if counts.len() == objects.len() && counts.iter().sum::<usize>() == held {
                objects
                    .zip(counts)
                    .for_each(|(object, count)| give(object, count));
            } else {
                return Ok(None);
            }
        }
        let mut bytes = Vec::new();
        writer.serialize(self.count(), None, &mut bytes)?;
        let size = bytes.len();
        breaker::grew(size);
        for handle in ColumnarReader::open(bytes)?.read_columns(NAME)? {
            if let DynamicColumn::Bool(column) = handle.open()? {
                return Ok(Some((column.index, size)));
            }
        }
        Ok(None)
    }
}

impl Columns {
    /// Which values each document has, of columns that are one ([`Self::is_one`]).
    fn index(&mut self) -> Option<&mut ColumnIndex> {
        if let Some(numbers) = self.numbers.first_mut() {
            return Some(match numbers {
                NumColumn::I64(column) => &mut column.index,
                NumColumn::U64(column) => &mut column.index,
                NumColumn::F64(column) => &mut column.index,
            });
        }
        if let Some(flags) = self.bools.first_mut() {
            return Some(&mut flags.index);
        }
        self.text.as_mut().map(|texts| &mut texts.ords.index)
    }
}

#[cfg(test)]
mod tests;
