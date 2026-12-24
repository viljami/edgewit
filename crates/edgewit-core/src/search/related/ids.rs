//! The ids of parents, numbered over the segments of a shard: each segment has numbers of its own for its texts.

use std::{collections::HashMap, io};

use tantivy::{DocId, SegmentReader};

use crate::{breaker, search::column::Columns};

/// Ids, each with its number.
#[derive(Debug, Default)]
pub struct Ids(HashMap<Box<str>, usize>);

impl Ids {
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, usize)> {
        self.0.iter().map(|(id, number)| (&**id, *number))
    }

    /// The numbers of the ids that `docs` have at `path`; a new id gets the next one.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn numbered(
        &mut self,
        reader: &SegmentReader,
        path: &str,
        docs: impl Iterator<Item = DocId>,
    ) -> io::Result<Vec<Option<usize>>> {
        read(reader, path, docs, &mut |id| {
            if let Some(number) = self.0.get(id) {
                return Some(*number);
            }
            let number = self.0.len();
            breaker::grew(id.len() + size_of::<(Box<str>, usize)>());
            self.0.insert(id.into(), number);
            Some(number)
        })
    }

    /// The numbers of the ids that `docs` have at `path` and that have one already.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn known(
        &self,
        reader: &SegmentReader,
        path: &str,
        docs: impl Iterator<Item = DocId>,
    ) -> io::Result<Vec<Option<usize>>> {
        read(reader, path, docs, &mut |id| self.0.get(id).copied())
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
