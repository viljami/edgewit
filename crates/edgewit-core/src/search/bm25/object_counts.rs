//! How many `nested` objects have a text at a path, and a word in it, told from the positions of the words (ADR 0276).
//! Counted once for each segment and remembered: a segment never changes, and deletes leave its words as they are.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use tantivy::{
    DocSet, Searcher, SegmentReader, TERMINATED, Term, index::SegmentId, postings::Postings,
    schema::IndexRecordOption,
};

use super::norms::{self, InObjects};
use crate::{similarity::Length, stop::Pace};

/// How many counts are remembered before all are forgotten.
const REMEMBERED: usize = 1 << 14;

type Known<K> = Mutex<BTreeMap<(SegmentId, K), Option<u64>>>;

/// What `known` has for `key` in the segment of `reader`, or else what `count` finds unless the search stops it.
fn remembered<K: Ord>(
    known: &Known<K>,
    (reader, key): (&SegmentReader, K),
    count: impl FnOnce(&K, &mut Pace) -> Option<u64>,
) -> Option<u64> {
    let key = (reader.segment_id(), key);
    let lock = || known.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = lock().get(&key) {
        return *found;
    }
    let mut pace = Pace::default();
    let found = count(&key.1, &mut pace);
    if !pace.late() {
        let mut known = lock();
        if known.len() >= REMEMBERED {
            known.clear();
        }
        known.insert(key, found);
    }
    found
}

/// How many objects of the documents of `searcher`, deleted ones included, have words at `path`; `None` when a document
/// with a text does not tell where its objects are.
#[must_use]
pub fn with_text(searcher: &Searcher, path: &str) -> Option<u64> {
    static KNOWN: Known<String> = Mutex::new(BTreeMap::new());
    let readers = searcher.segment_readers().iter();
    let counts = readers.map(|reader| {
        remembered(&KNOWN, (reader, path.to_owned()), |path, pace| {
            let Some(norms) = norms::norms(reader, path, Length::Places) else {
                return Some(0);
            };
            let objects = InObjects::open(reader, path)?;
            let mut sum = 0;
            for doc in (0..reader.max_doc()).filter(|doc| norms.has(*doc)) {
                let (places, _) = objects.of(doc);
                if places.is_empty() || pace.late() {
                    return None;
                }
                sum += places
                    .iter()
                    .map(|places| u64::from(*places > 0))
                    .sum::<u64>();
            }
            Some(sum)
        })
    });
    counts.sum()
}

/// How many objects of the documents of `searcher`, deleted ones included, have `term` in their text at `path`, where
/// every document tells where its objects are.
#[must_use]
pub fn holding(searcher: &Searcher, path: &str, term: &Term) -> u64 {
    static KNOWN: Known<Term> = Mutex::new(BTreeMap::new());
    let readers = searcher.segment_readers().iter();
    let counts = readers.map(|reader| {
        remembered(&KNOWN, (reader, term.clone()), |term, pace| {
            count(reader, path, term, pace).ok().flatten()
        })
    });
    counts.map(Option::unwrap_or_default).sum()
}

fn count(
    reader: &SegmentReader,
    path: &str,
    term: &Term,
    pace: &mut Pace,
) -> tantivy::Result<Option<u64>> {
    let index = reader.inverted_index(term.field())?;
    let option = IndexRecordOption::WithFreqsAndPositions;
    let (Some(mut postings), Some(objects)) = (
        index.read_postings(term, option)?,
        InObjects::open(reader, path),
    ) else {
        return Ok(Some(0));
    };
    let mut sum = 0;
    let mut positions = Vec::new();
    while postings.doc() != TERMINATED && !pace.late() {
        if postings.term_freq() == 1 {
            sum += 1;
        } else {
            postings.positions(&mut positions);
            let (places, _) = objects.of(postings.doc());
            let mut end = 0;
            let ends = places.iter().map(|places| {
                end += places;
                end
            });
            sum += objects_with(&positions, ends);
        }
        postings.advance();
    }
    Ok(Some(sum))
}

/// How many of the objects, whose texts end at `ends`, have one of `positions`; both rise.
fn objects_with(positions: &[u32], ends: impl Iterator<Item = u32>) -> u64 {
    let mut rest = positions;
    ends.map(|end| {
        let inside = rest.partition_point(|position| *position < end);
        rest = &rest[inside..];
        u64::from(inside > 0)
    })
    .sum()
}
