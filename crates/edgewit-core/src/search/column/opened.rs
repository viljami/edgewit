//! The columns of the segments that shards read, kept open between searches: opening one reads a line for every 512
//! documents of its segment. An open column keeps the file of its segment, so only those of the segments that a shard
//! still reads are kept ([`Live`]): the files of merged segments go when they are no longer of use.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use tantivy::{Searcher, SegmentReader, columnar::DynamicColumn, index::SegmentId};

use crate::breaker::kinds::FIELDDATA;

/// The part of `indices.breaker.fielddata.limit` that open columns may take: one in so many.
const PART: u64 = 20;

/// The columns of a name: one per type of value.
pub type Opened = Arc<[DynamicColumn]>;

#[derive(Default)]
struct Shelf {
    segments: HashMap<SegmentId, Segment>,
    bytes: u64,
}

/// A segment that shards read.
#[derive(Default)]
struct Segment {
    /// How many shards do: those of a node can share a segment, such as those of an index and its clone.
    shards: usize,
    columns: HashMap<String, Opened>,
    bytes: u64,
}

static SHELF: LazyLock<RwLock<Shelf>> = LazyLock::new(RwLock::default);

fn shelf() -> RwLockReadGuard<'static, Shelf> {
    SHELF.read().unwrap_or_else(PoisonError::into_inner)
}

fn shelf_mut() -> RwLockWriteGuard<'static, Shelf> {
    SHELF.write().unwrap_or_else(PoisonError::into_inner)
}

/// The columns called `name` of the segment `reader`.
///
/// # Errors
///
/// Any tantivy failure.
pub fn columns(reader: &SegmentReader, name: &str) -> tantivy::Result<Opened> {
    let segment = reader.segment_id();
    if let Some(found) = shelf().get(segment, name) {
        return Ok(found);
    }
    let handles = reader.fast_fields().dynamic_column_handles(name)?;
    let opened: Opened = handles
        .iter()
        .map(tantivy::columnar::DynamicColumnHandle::open)
        .collect::<Result<_, _>>()?;
    let bytes = size(reader, name, opened.len());
    shelf_mut().keep(segment, name, &opened, bytes, FIELDDATA.room() / PART);
    Ok(opened)
}

/// About what `count` columns called `name` take: a line is less than 64 bytes.
fn size(reader: &SegmentReader, name: &str, count: usize) -> u64 {
    let lines = u64::from(reader.max_doc()) / 8;
    (name.len() + size_of::<Opened>()) as u64 + count as u64 * (lines + 1024)
}

impl Shelf {
    fn get(&self, segment: SegmentId, name: &str) -> Option<Opened> {
        self.segments.get(&segment)?.columns.get(name).cloned()
    }

    /// Keeps `opened`, which takes `bytes`, if shards read `segment`, unless that is over `limit`. When there is no
    /// place left for it, all others go.
    fn keep(&mut self, segment: SegmentId, name: &str, opened: &Opened, bytes: u64, limit: u64) {
        if bytes > limit || !self.segments.contains_key(&segment) {
            return;
        }
        if self.bytes.saturating_add(bytes) > limit {
            for segment in self.segments.values_mut() {
                segment.columns.clear();
                segment.bytes = 0;
            }
            self.bytes = 0;
        }
        if let Some(of) = self.segments.get_mut(&segment)
            && of
                .columns
                .insert(name.to_owned(), Arc::clone(opened))
                .is_none()
        {
            of.bytes += bytes;
            self.bytes += bytes;
        }
    }

    fn read(&mut self, segment: SegmentId) {
        self.segments.entry(segment).or_default().shards += 1;
    }

    fn leave(&mut self, segment: SegmentId) {
        if let Some(of) = self.segments.get_mut(&segment) {
            of.shards -= 1;
            if of.shards == 0 {
                self.bytes -= of.bytes;
                self.segments.remove(&segment);
            }
        }
    }
}

/// The segments that a shard reads. Dropping it lets go of their columns.
#[derive(Default)]
pub struct Live(Vec<SegmentId>);

impl Live {
    /// The shard reads the segments of `searcher` from now on, and no others.
    pub fn follow(&mut self, searcher: &Searcher) {
        let segments = searcher.segment_readers().iter();
        self.change(segments.map(SegmentReader::segment_id).collect());
    }

    fn change(&mut self, segments: Vec<SegmentId>) {
        let mut kept = shelf_mut();
        for &segment in &segments {
            kept.read(segment);
        }
        for segment in std::mem::replace(&mut self.0, segments) {
            kept.leave(segment);
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.change(Vec::new());
    }
}

#[cfg(test)]
mod tests;
