//! How long the texts of a field are, from the columns of a segment.

use std::{
    collections::BTreeMap,
    fmt::Debug,
    sync::{Mutex, PoisonError},
};

use tantivy::{
    DocId, Searcher, SegmentReader,
    columnar::{Column, ColumnIndex, DynamicColumn},
    index::SegmentId,
};

use crate::{
    search::column::opened,
    similarity::Length,
    store::{NORMS, OBJECTS, SHARED},
};

/// The lengths of the texts of a field in a segment.
pub(super) struct Norms {
    places: Numbers,
    /// How many words are at the place of another, where they count.
    shared: Option<Numbers>,
}

impl Norms {
    /// Whether `doc` has a text.
    pub(super) fn has(&self, doc: DocId) -> bool {
        self.places.at(doc).is_some()
    }

    /// The length of the text of `doc`; 0 without one.
    #[inline]
    pub(super) fn first(&self, doc: DocId) -> i64 {
        let shared = self.shared.as_ref().map_or(0, |shared| shared.first(doc));
        self.places.first(doc) + shared
    }
}

/// The lengths of the texts at `path` that `length` counts; `None` where the segment has none.
pub(super) fn norms(reader: &SegmentReader, path: &str, length: Length) -> Option<Norms> {
    Some(Norms {
        places: numbers(reader, path)?,
        shared: match length {
            Length::Words => numbers(reader, &format!("{path}{SHARED}")),
            Length::Places | Length::One => None,
        },
    })
}

/// Where the texts of a field are that `nested` objects have, and how long they are (ADR 0274).
pub(super) struct InObjects {
    places: Numbers,
    lengths: Numbers,
}

impl InObjects {
    /// Those at `path`; `None` where no document of the segment tells.
    pub(super) fn open(reader: &SegmentReader, path: &str) -> Option<Self> {
        let [places, lengths] = OBJECTS.map(|name| numbers(reader, &format!("{path}{name}")));
        Some(Self {
            places: places?,
            lengths: lengths?,
        })
    }

    /// How many positions the texts of each object of `doc` take after those before, and their lengths.
    pub(super) fn of(&self, doc: DocId) -> (Vec<u32>, Vec<u32>) {
        (self.places.each(doc), self.lengths.each(doc))
    }
}

/// A `_norms` column in a segment: tantivy keeps a JSON number as `i64` or `u64`.
enum Numbers {
    I64(Column<i64>),
    U64(Column<u64>),
}

impl Numbers {
    fn at(&self, doc: DocId) -> Option<i64> {
        match self {
            Self::I64(column) => column.first(doc),
            Self::U64(column) => column
                .first(doc)
                .and_then(|length| i64::try_from(length).ok()),
        }
    }

    /// All of `doc`, in order, that a `u32` holds.
    fn each(&self, doc: DocId) -> Vec<u32> {
        match self {
            Self::I64(column) => column
                .values_for_doc(doc)
                .filter_map(|n| n.try_into().ok())
                .collect(),
            Self::U64(column) => column
                .values_for_doc(doc)
                .filter_map(|n| n.try_into().ok())
                .collect(),
        }
    }

    #[inline]
    fn first(&self, doc: DocId) -> i64 {
        match self {
            Self::I64(column) => first(column, doc).unwrap_or(0),
            Self::U64(column) => first(column, doc)
                .and_then(|length| i64::try_from(length).ok())
                .unwrap_or(0),
        }
    }
}

/// The first value of `doc`, at once where every document has one, as the texts of most logs do.
#[inline]
fn first<T: PartialOrd + Copy + Debug + Send + Sync + 'static>(
    column: &Column<T>,
    doc: DocId,
) -> Option<T> {
    match column.index {
        ColumnIndex::Full => Some(column.values.get_val(doc)),
        _ => column.first(doc),
    }
}

/// Documents with a `text` value at `path` but no tokens in it, in segments without deleted documents: those that
/// Lucene's hit count leaves out of an `exists` query, since it counts such a segment from the term statistics.
#[must_use]
pub fn uncounted(searcher: &Searcher, path: &str) -> u64 {
    searcher
        .segment_readers()
        .iter()
        .filter(|reader| !reader.has_deletes())
        .map(|reader| Lengths::of(reader, path).empty)
        .sum()
}

/// What a segment's lengths column of one text path holds, read once per segment and path: a segment never changes
/// once written, and deletes leave its columns as they are.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Lengths {
    /// Documents with text at the path, and their lengths summed.
    pub with_text: u64,
    pub total: u64,
    /// Documents whose text at the path has no terms.
    empty: u64,
}

impl Lengths {
    pub(super) fn of(reader: &SegmentReader, path: &str) -> Self {
        static CACHE: Mutex<BTreeMap<(SegmentId, String), Lengths>> = Mutex::new(BTreeMap::new());
        let key = (reader.segment_id(), path.to_owned());
        if let Some(found) = CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return *found;
        }
        let mut lengths = Self::default();
        if let Some(column) = numbers(reader, path) {
            for doc in 0..reader.max_doc() {
                match column.at(doc) {
                    Some(0) => lengths.empty += 1,
                    Some(length) => {
                        lengths.with_text += 1;
                        lengths.total += u64::try_from(length).unwrap_or(0);
                    }
                    None => {}
                }
            }
        }
        if let Some(column) = numbers(reader, &format!("{path}{SHARED}")) {
            for doc in 0..reader.max_doc() {
                lengths.total += u64::try_from(column.first(doc)).unwrap_or(0);
            }
        }
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        // Merged-away segments leave entries behind: start over now and then rather than grow without end.
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(key, lengths);
        lengths
    }
}

fn numbers(reader: &SegmentReader, path: &str) -> Option<Numbers> {
    let columns = opened::columns(reader, &format!("{NORMS}.{path}")).ok()?;
    columns.iter().find_map(|column| match column {
        DynamicColumn::I64(column) => Some(Numbers::I64(column.clone())),
        DynamicColumn::U64(column) => Some(Numbers::U64(column.clone())),
        _ => None,
    })
}
