//! The ids of parents, numbered over the segments of a shard: each segment has numbers of its own for its texts.

use std::{collections::HashMap, io, sync::Arc};

use tantivy::{DocId, Searcher, SegmentOrdinal, SegmentReader};

use crate::{
    breaker,
    search::column::{Columns, Keywords},
};
use ordinals::Ordinals;

mod ordinals;

/// From this many documents on, they may be worth the numbers of all ids.
const MANY: usize = if cfg!(test) { 1 << 10 } else { 1 << 14 };

/// Ids, each with its number.
#[derive(Debug)]
pub enum Ids {
    /// Those met so far.
    Met(HashMap<Box<str>, usize>),
    /// All of the shard.
    All(Arc<Ordinals>),
}

impl Ids {
    /// How many documents of the segments of `searcher` it takes to be worth the numbers of all ids at `path`, as these are
    /// read once for every id.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn worth_all(searcher: &Searcher, path: &str) -> io::Result<usize> {
        let mut ids = 0;
        for reader in searcher.segment_readers() {
            let columns = Columns::open(reader, path).map_err(io::Error::other)?;
            ids += columns.only_text().map_or(0, Keywords::num_terms);
        }
        Ok(MANY.max(ids / 4))
    }

    /// For `docs` documents with ids at `path`.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn of(searcher: &Searcher, path: &str, docs: usize) -> io::Result<Self> {
        if docs < Self::worth_all(searcher, path)? {
            return Ok(Self::Met(HashMap::new()));
        }
        Ordinals::of(searcher, path).map(Self::All)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Met(ids) => ids.len(),
            Self::All(ordinals) => ordinals.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The numbers of the ids that `docs` of a segment have at `path`; a new id gets the next one.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn numbered(
        &mut self,
        segment: (SegmentOrdinal, &SegmentReader),
        path: &str,
        docs: impl Iterator<Item = DocId>,
    ) -> io::Result<Vec<Option<usize>>> {
        let ids = match self {
            Self::Met(ids) => ids,
            Self::All(ordinals) => return ordinals.numbers(segment, path, docs),
        };
        read(segment.1, path, docs, &mut |id| {
            if let Some(number) = ids.get(id) {
                return Some(*number);
            }
            let number = ids.len();
            breaker::grew(id.len() + size_of::<(Box<str>, usize)>());
            ids.insert(id.into(), number);
            Some(number)
        })
    }

    /// The numbers of the ids that `docs` of a segment have at `path` and that have one already.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn known(
        &self,
        segment: (SegmentOrdinal, &SegmentReader),
        path: &str,
        docs: impl Iterator<Item = DocId>,
    ) -> io::Result<Vec<Option<usize>>> {
        match self {
            Self::Met(ids) => read(segment.1, path, docs, &mut |id| ids.get(id).copied()),
            Self::All(ordinals) => ordinals.numbers(segment, path, docs),
        }
    }
}

/// What `number` gives for the id that each of `docs` has at `path`, asked once for each id.
fn read(
    reader: &SegmentReader,
    path: &str,
    docs: impl Iterator<Item = DocId>,
    number: &mut dyn FnMut(&str) -> Option<usize>,
) -> io::Result<Vec<Option<usize>>> {
    let columns = Columns::open(reader, path).map_err(io::Error::other)?;
    let Some(column) = columns.only_text() else {
        return Ok(docs.map(|_| None).collect());
    };
    let ords: Vec<Option<u64>> = docs.map(|doc| column.ords().first(doc)).collect();
    let mut different: Vec<u64> = ords.iter().copied().flatten().collect();
    different.sort_unstable();
    different.dedup();
    let mut numbers = Vec::with_capacity(different.len());
    column
        .dictionary()
        .sorted_ords_to_term_cb(&different, |id| {
            numbers.push(std::str::from_utf8(id).ok().and_then(&mut *number));
        })?;
    let numbers = ords.into_iter().map(|ord| {
        let place = different.binary_search(&ord?).ok()?;
        *numbers.get(place)?
    });
    Ok(numbers.collect())
}
