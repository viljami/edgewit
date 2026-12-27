//! The ids of parents, numbered over the segments of a shard: each segment has numbers of its own for its texts.

use std::{collections::HashMap, io, sync::Arc};

use tantivy::{DocId, Searcher, SegmentOrdinal, SegmentReader};

use crate::{
    breaker,
    search::column::{Columns, Keywords},
};
use ordinals::Ordinals;

mod ordinals;

/// Up to this many ids are looked up one by one, or one for [`SPARSE`] documents if that is more. Else all documents of the
/// other side are read.
const FEW: usize = 1024;
const SPARSE: u64 = 128;
/// From this many documents on, they may be worth making the numbers of all ids.
const MANY: usize = if cfg!(test) { 1 << 10 } else { 1 << 14 };

/// Ids, each with its number.
#[derive(Debug)]
pub enum Ids {
    /// Those met so far.
    Met(HashMap<Box<str>, u32>),
    /// All of the shard.
    All(Arc<Ordinals>),
}

impl Ids {
    /// How many documents of the segments of `searcher` it takes to be worth the numbers of all ids at `path`. To make these
    /// takes reading every id; when they are there, they are as good as those of the ids met once these are not few.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn worth_all(searcher: &Searcher, path: &str) -> io::Result<usize> {
        if Ordinals::are_there(searcher, path) {
            return Ok(few(searcher) + 1);
        }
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
        docs: &[DocId],
    ) -> io::Result<Vec<Option<u32>>> {
        let ids = match self {
            Self::Met(ids) => ids,
            Self::All(ordinals) => return ordinals.numbers(segment, path, docs),
        };
        read(segment.1, path, docs, &mut |id| {
            if let Some(number) = ids.get(id) {
                return Some(*number);
            }
            let number = u32::try_from(ids.len()).ok()?;
            breaker::grew(id.len() + size_of::<(Box<str>, u32)>());
            ids.insert(id.into(), number);
            Some(number)
        })
    }

    /// The ids at `path` whose numbers `is_taken`, unless these are more than are worth looking up one by one.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn few(
        &self,
        searcher: &Searcher,
        path: &str,
        is_taken: &dyn Fn(u32) -> bool,
    ) -> io::Result<Option<Vec<String>>> {
        let most = few(searcher);
        match self {
            Self::Met(ids) => {
                let taken = ids.iter().filter(|(_, number)| is_taken(**number));
                let taken: Vec<String> =
                    taken.map(|(id, _)| id.to_string()).take(most + 1).collect();
                Ok((taken.len() <= most).then_some(taken))
            }
            Self::All(ordinals) => {
                let all = 0..u32::try_from(ordinals.len()).unwrap_or(u32::MAX);
                let taken: Vec<u32> = all
                    .filter(|number| is_taken(*number))
                    .take(most + 1)
                    .collect();
                if taken.len() > most {
                    return Ok(None);
                }
                ordinals.texts(searcher, path, taken).map(Some)
            }
        }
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
        docs: &[DocId],
    ) -> io::Result<Vec<Option<u32>>> {
        match self {
            Self::Met(ids) => read(segment.1, path, docs, &mut |id| ids.get(id).copied()),
            Self::All(ordinals) => ordinals.numbers(segment, path, docs),
        }
    }
}

/// The most ids that are looked up one by one.
fn few(searcher: &Searcher) -> usize {
    FEW.max(usize::try_from(searcher.num_docs() / SPARSE).unwrap_or(usize::MAX))
}

/// What `number` gives for the id that each of `docs` has at `path`, asked once for each id.
fn read(
    reader: &SegmentReader,
    path: &str,
    docs: &[DocId],
    number: &mut dyn FnMut(&str) -> Option<u32>,
) -> io::Result<Vec<Option<u32>>> {
    let columns = Columns::open(reader, path).map_err(io::Error::other)?;
    let Some(column) = columns.only_text() else {
        return Ok(vec![None; docs.len()]);
    };
    let ords: Vec<Option<u64>> = docs.iter().map(|doc| column.ords().first(*doc)).collect();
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
