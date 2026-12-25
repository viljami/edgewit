//! A number for every id of a shard, as Lucene's global ordinals: made when the first wide search needs them, and kept for
//! as long as the shard has the same segments (ADR 0275).

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    io,
    sync::{Arc, Mutex, PoisonError},
};

use tantivy::{DocId, Searcher, SegmentOrdinal, SegmentReader, index::SegmentId};

use crate::{search::column::Columns, stop::Pace};

/// How many bytes are kept before all are forgotten.
const BYTES: usize = 64 << 20;

/// The number of each id, in the order of their texts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ordinals {
    len: usize,
    /// For each segment, the numbers of its texts; none when there is one segment, whose own numbers they are.
    segments: Vec<Vec<u32>>,
}

impl Ordinals {
    /// Of the ids at `path` in the segments of `searcher`.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn of(searcher: &Searcher, path: &str) -> io::Result<Arc<Self>> {
        type Known = BTreeMap<(Vec<SegmentId>, String), Arc<Ordinals>>;
        static KNOWN: Mutex<Known> = Mutex::new(BTreeMap::new());
        let readers = searcher.segment_readers();
        let segments = readers.iter().map(SegmentReader::segment_id).collect();
        let key = (segments, path.to_owned());
        let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ordinals) = known().get(&key) {
            return Ok(Arc::clone(ordinals));
        }
        let ordinals = Arc::new(Self::read(readers, path)?);
        let mut known = known();
        let bytes: usize = known.values().map(|known| known.bytes()).sum();
        if bytes + ordinals.bytes() > BYTES {
            known.clear();
        }
        known.insert(key, Arc::clone(&ordinals));
        Ok(ordinals)
    }

    fn read(readers: &[SegmentReader], path: &str) -> io::Result<Self> {
        let columns: Vec<Columns> = readers
            .iter()
            .map(|reader| Columns::open(reader, path).map_err(io::Error::other))
            .collect::<io::Result<_>>()?;
        let texts = || columns.iter().map(Columns::only_text);
        if let [column] = &*texts().collect::<Vec<_>>() {
            let len = column.map_or(0, |column| column.num_terms());
            return Ok(Self {
                len,
                segments: Vec::new(),
            });
        }
        let mut segments = Vec::new();
        let mut streams = Vec::new();
        let mut next = BinaryHeap::new();
        for (segment, column) in texts().enumerate() {
            segments.push(Vec::with_capacity(
                column.map_or(0, |column| column.num_terms()),
            ));
            let mut stream = column
                .map(|column| column.dictionary().stream())
                .transpose()?;
            if let Some(stream) = &mut stream
                && stream.advance()
            {
                next.push(Reverse((stream.key().to_vec(), segment)));
            }
            streams.push(stream);
        }
        let mut len = 0;
        let mut last: Option<Vec<u8>> = None;
        let mut pace = Pace::default();
        // The least id of all segments, again and again.
        while let Some(Reverse((id, segment))) = next.pop() {
            if pace.late() {
                break;
            }
            let mut buffer = if last.as_ref() == Some(&id) {
                id
            } else {
                len += 1;
                last.replace(id).unwrap_or_default()
            };
            segments[segment].push(len - 1);
            if let Some(stream) = &mut streams[segment]
                && stream.advance()
            {
                buffer.clear();
                buffer.extend_from_slice(stream.key());
                next.push(Reverse((buffer, segment)));
            }
        }
        Ok(Self {
            len: len as usize,
            segments,
        })
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    fn bytes(&self) -> usize {
        self.segments
            .iter()
            .map(|numbers| size_of_val(&**numbers))
            .sum()
    }

    /// The numbers of the ids that `docs` of a segment have at `path`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn numbers(
        &self,
        (segment, reader): (SegmentOrdinal, &SegmentReader),
        path: &str,
        docs: impl Iterator<Item = DocId>,
    ) -> io::Result<Vec<Option<usize>>> {
        let columns = Columns::open(reader, path).map_err(io::Error::other)?;
        let Some(column) = columns.only_text() else {
            return Ok(docs.map(|_| None).collect());
        };
        let numbers = self.segments.get(segment as usize);
        let number = |doc: DocId| {
            let ord = usize::try_from(column.ords().first(doc)?).ok()?;
            match numbers {
                None => Some(ord),
                Some(numbers) => numbers.get(ord).map(|number| *number as usize),
            }
        };
        Ok(docs.map(number).collect())
    }
}
