//! The vectors of a shard compared with one, and the nearest of them kept.

use std::{cmp::Ordering, collections::BinaryHeap};

use tantivy::{
    DocAddress, DocId, Searcher, SegmentReader, TERMINATED,
    columnar::{Column, DynamicColumn},
    query::{EnableScoring, Weight},
};

use super::Within;
use crate::{
    breaker::{self, Charge},
    error::IndexError,
    mapping::KnnField,
    search::compile::Compiled,
    stop::Pace,
    store::{NORMS, vectors},
    vector::{
        packed,
        sketch::{self, Sketched},
        space::Probe,
    },
};

/// A search for the vectors nearest to `probe`.
#[derive(Clone, Copy)]
pub struct Scan<'a> {
    pub path: &'a str,
    pub field: &'a KnnField,
    pub probe: &'a Probe,
    pub within: Within,
    /// How many to keep.
    pub most: Option<usize>,
    /// What compares sketches, when the field has them, and how many of the nearest to compare in full.
    pub first: Option<(&'a Sketched, usize)>,
}

/// A document at a distance. The greatest is the farthest, and of those as far the last.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Found {
    distance: f32,
    at: DocAddress,
}

impl Eq for Found {}

impl Ord for Found {
    fn cmp(&self, other: &Self) -> Ordering {
        let by_distance = self.distance.total_cmp(&other.distance);
        by_distance.then_with(|| self.at.cmp(&other.at))
    }
}

impl PartialOrd for Found {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Which documents to compare.
#[derive(Clone, Copy)]
enum Among<'a> {
    All,
    Matching(&'a dyn Weight),
    /// These, in order.
    Found(&'a [(DocAddress, f32)]),
}

impl Scan<'_> {
    /// The documents found among those that match `filter`, in order, each with its distance.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn run(
        &self,
        searcher: &Searcher,
        filter: Option<&Compiled>,
    ) -> Result<Vec<(DocAddress, f32)>, IndexError> {
        let scoring = EnableScoring::disabled_from_searcher(searcher);
        let filter = filter.map(|filter| filter.weight(scoring));
        let filter = filter.transpose().map_err(io)?;
        let among = filter.as_deref().map_or(Among::All, Among::Matching);
        let Some((sketched, most)) = self.first else {
            return self.pass(searcher, among, None, self.most);
        };
        let near = self.pass(searcher, among, Some(sketched), Some(most))?;
        self.pass(searcher, Among::Found(&near), None, self.most)
    }

    /// The `most` nearest documents of `among`, by their sketches when `sketched` compares those.
    fn pass(
        &self,
        searcher: &Searcher,
        among: Among<'_>,
        sketched: Option<&Sketched>,
        most: Option<usize>,
    ) -> Result<Vec<(DocAddress, f32)>, IndexError> {
        let mut nearest = Nearest::new(most);
        let mut pace = Pace::default();
        for (segment, reader) in (0..).zip(searcher.segment_readers()) {
            let Some(mut compare) = Compare::open(self, reader, sketched).map_err(io)? else {
                continue;
            };
            let mut take = |doc| {
                let alive = reader.alive_bitset();
                if alive.is_none_or(|alive| alive.is_alive(doc))
                    && let Some(distance) = compare.distance(doc)
                {
                    nearest.take(DocAddress::new(segment, doc), distance);
                }
                !pace.late() && !breaker::tripped()
            };
            match among {
                Among::All => {
                    (0..reader.max_doc()).all(&mut take);
                }
                Among::Matching(filter) => {
                    let mut docs = filter.scorer(reader, 1.0).map_err(io)?;
                    let mut doc = docs.doc();
                    while doc != TERMINATED && take(doc) {
                        doc = docs.advance();
                    }
                }
                Among::Found(found) => {
                    let start = found.partition_point(|(at, _)| at.segment_ord < segment);
                    let own = found[start..].iter();
                    own.take_while(|(at, _)| at.segment_ord == segment)
                        .all(|(at, _)| take(at.doc_id));
                }
            }
        }
        nearest.in_order()
    }
}

fn io(err: tantivy::TantivyError) -> IndexError {
    std::io::Error::other(err).into()
}

/// The nearest documents seen.
pub struct Nearest {
    most: usize,
    charge: Charge,
    found: BinaryHeap<Found>,
}

impl Nearest {
    /// None yet, `most` later.
    pub fn new(most: Option<usize>) -> Self {
        Self {
            most: most.unwrap_or(usize::MAX),
            charge: Charge::new(),
            found: BinaryHeap::new(),
        }
    }

    pub fn take(&mut self, at: DocAddress, distance: f32) {
        let found = Found { distance, at };
        if self.found.len() < self.most {
            breaker::grew(size_of::<Found>());
            self.found.push(found);
        } else if let Some(mut farthest) = self.found.peek_mut()
            && found < *farthest
        {
            *farthest = found;
        }
    }

    /// The documents kept, in order, each with its distance.
    ///
    /// # Errors
    ///
    /// The memory limit's.
    pub fn in_order(self) -> Result<Vec<(DocAddress, f32)>, IndexError> {
        self.charge.check("the nearest vectors")?;
        let found = self.found.into_iter();
        let mut found: Vec<_> = found.map(|found| (found.at, found.distance)).collect();
        found.sort_unstable_by_key(|(at, _)| *at);
        Ok(found)
    }
}

/// Reads one vector after the other into the same memory.
struct Compare<'a> {
    scan: &'a Scan<'a>,
    vectors: Vectors,
    sketches: Option<(&'a Sketched, Vectors)>,
    words: Vec<u64>,
    vector: Vec<f32>,
}

impl<'a> Compare<'a> {
    /// For the vectors of a segment, when it has any, or their sketches.
    fn open(
        scan: &'a Scan<'a>,
        reader: &SegmentReader,
        compared_by: Option<&'a Sketched>,
    ) -> tantivy::Result<Option<Self>> {
        let Some(vectors) = Vectors::open(reader, scan.path)? else {
            return Ok(None);
        };
        let sketches = match compared_by {
            Some(sketched) => Vectors::open(reader, &vectors::sketch_path(scan.path))?
                .map(|sketches| (sketched, sketches)),
            None => None,
        };
        Ok(Some(Self {
            scan,
            vectors,
            sketches,
            words: Vec::new(),
            vector: vec![0.0; scan.field.data_type().length(scan.field.dimension())],
        }))
    }

    /// How far the nearest vector of `doc` is, when it has one that is near enough; by its sketch, about. The vectors of
    /// its objects follow each other.
    fn distance(&mut self, doc: DocId) -> Option<f32> {
        if let Some((sketched, sketches)) = &mut self.sketches {
            sketches.read(doc, &mut self.words);
            let sketches = self
                .words
                .chunks(sketch::words(self.scan.field.dimension()));
            let distances = sketches.map(|sketch| sketched.distance(sketch));
            // A document from before there were sketches has none.
            if let Some(nearest) = distances.reduce(f32::min) {
                return Some(nearest);
            }
        }
        self.vectors.read(doc, &mut self.words);
        let data_type = self.scan.field.data_type();
        let mut nearest: Option<f32> = None;
        for words in self
            .words
            .chunks(packed::words(data_type, self.vector.len()))
        {
            packed::unpack(data_type, words, &mut self.vector);
            let distance = self.scan.probe.distance(&self.vector);
            if self.scan.within.takes(distance) {
                nearest = Some(nearest.map_or(distance, |nearest| nearest.min(distance)));
            }
        }
        nearest
    }
}

/// The vectors of a segment, as the whole numbers of [`packed`].
enum Vectors {
    /// What the column is when it has a number above those of an `i64`.
    Wide(Column<u64>),
    /// With the numbers last read.
    Narrow(Column<i64>, Vec<i64>),
}

impl Vectors {
    fn open(reader: &SegmentReader, path: &str) -> tantivy::Result<Option<Self>> {
        let handles = reader
            .fast_fields()
            .dynamic_column_handles(&format!("{NORMS}.{path}"))?;
        for handle in handles {
            match handle.open()? {
                DynamicColumn::U64(column) => return Ok(Some(Self::Wide(column))),
                DynamicColumn::I64(column) => return Ok(Some(Self::Narrow(column, Vec::new()))),
                _ => {}
            }
        }
        Ok(None)
    }

    /// The numbers of `doc` into `words`: none when it has no vector.
    fn read(&mut self, doc: DocId, words: &mut Vec<u64>) {
        words.clear();
        // Reading a range at once is far faster than one number after the other.
        match self {
            Self::Wide(column) => {
                let rows = column.index.value_row_ids(doc);
                words.resize(rows.len(), 0);
                column.values.get_range(rows.start.into(), words);
            }
            Self::Narrow(column, read) => {
                let rows = column.index.value_row_ids(doc);
                read.resize(rows.len(), 0);
                column.values.get_range(rows.start.into(), read);
                words.extend(read.iter().map(|word| word.cast_unsigned()));
            }
        }
    }
}
