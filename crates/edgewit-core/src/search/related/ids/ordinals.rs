//! A number for every id of a shard, as Lucene's global ordinals: made when the first wide search needs them, and kept for
//! as long as the shard has the same segments (ADR 0275).

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use tantivy::{DocId, Searcher, SegmentOrdinal, SegmentReader, index::SegmentId};

use crate::{
    search::column::{Columns, Keywords},
    stop::Pace,
};

/// How many bytes are kept before all are forgotten.
const BYTES: usize = 64 << 20;
/// How many documents are read at a time.
const BLOCK: usize = 1 << 10;

/// The segments and the path of the ids.
type Place = (Vec<SegmentId>, String);

/// Those made before.
fn known() -> MutexGuard<'static, BTreeMap<Place, Arc<Ordinals>>> {
    static KNOWN: Mutex<BTreeMap<Place, Arc<Ordinals>>> = Mutex::new(BTreeMap::new());
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(searcher: &Searcher, path: &str) -> Place {
    let readers = searcher.segment_readers().iter();
    (
        readers.map(SegmentReader::segment_id).collect(),
        path.to_owned(),
    )
}

/// The number of each id, in the order of their texts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ordinals {
    len: usize,
    /// For each segment, the numbers of its texts; none when there is one segment, whose own numbers they are.
    segments: Vec<Vec<u32>>,
}

impl Ordinals {
    /// Whether nothing needs reading for those at `path`: one segment has them, or a search made them before.
    pub fn are_there(searcher: &Searcher, path: &str) -> bool {
        searcher.segment_readers().len() == 1 || known().contains_key(&key(searcher, path))
    }

    /// Of the ids at `path` in the segments of `searcher`.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn of(searcher: &Searcher, path: &str) -> io::Result<Arc<Self>> {
        let key = key(searcher, path);
        if let Some(ordinals) = known().get(&key) {
            return Ok(Arc::clone(ordinals));
        }
        let ordinals = Arc::new(Self::read(searcher.segment_readers(), path)?);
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
            let len = column.map_or(0, Keywords::num_terms);
            return Ok(Self {
                len,
                segments: Vec::new(),
            });
        }
        let mut segments = Vec::new();
        let mut streams = Vec::new();
        let mut next = BinaryHeap::new();
        for (segment, column) in texts().enumerate() {
            segments.push(Vec::with_capacity(column.map_or(0, Keywords::num_terms)));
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

    /// The ids at `path` that have `numbers`, which are in order.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn texts(
        &self,
        searcher: &Searcher,
        path: &str,
        mut numbers: Vec<u32>,
    ) -> io::Result<Vec<String>> {
        let mut texts = Vec::with_capacity(numbers.len());
        for (segment, reader) in searcher.segment_readers().iter().enumerate() {
            let columns = Columns::open(reader, path).map_err(io::Error::other)?;
            let Some(column) = columns.only_text() else {
                continue;
            };
            let mut ords = Vec::new();
            // Each id is read from the first segment that has it.
            numbers.retain(|number| {
                let ord = match self.segments.get(segment) {
                    None => Some(u64::from(*number)),
                    Some(all) => all
                        .binary_search(number)
                        .ok()
                        .and_then(|ord| ord.try_into().ok()),
                };
                ords.extend(ord);
                ord.is_none()
            });
            column.dictionary().sorted_ords_to_term_cb(&ords, |id| {
                texts.push(String::from_utf8_lossy(id).into_owned());
            })?;
        }
        Ok(texts)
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
        docs: &[DocId],
    ) -> io::Result<Vec<Option<u32>>> {
        let columns = Columns::open(reader, path).map_err(io::Error::other)?;
        let Some(column) = columns.only_text() else {
            return Ok(vec![None; docs.len()]);
        };
        let mut numbers = Vec::with_capacity(docs.len());
        let mut ords = [None; BLOCK];
        for docs in docs.chunks(BLOCK) {
            ords.fill(None);
            let ords = &mut ords[..docs.len()];
            column.ords().first_vals(docs, ords);
            match self.segments.get(segment as usize) {
                None => numbers.extend(ords.iter().map(|ord| u32::try_from((*ord)?).ok())),
                Some(all) => numbers.extend(ords.iter().map(|ord| {
                    let ord = usize::try_from((*ord)?).ok()?;
                    all.get(ord).copied()
                })),
            }
        }
        Ok(numbers)
    }
}
