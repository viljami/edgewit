//! The documents of a [`ColumnQuery`](super::ColumnQuery) found lazily, a block of documents at a time: iterating
//! reads only the blocks reached, so a collector that stops early stops reading the column; seeking past the current
//! block checks the target's own values first, so a sparse clause beside this one in a conjunction reads the column
//! only at its own documents.

use tantivy::{DocId, DocSet, Score, TERMINATED, query::Scorer};

use super::{Columns, Test, spans::Bounds, texts};
use crate::stop;

/// How many documents one block covers when iterating.
const BLOCK: DocId = 4096;

/// How many documents the first block after a missed seek covers; the blocks after it double up to [`BLOCK`].
const PROBE: DocId = 64;

pub struct ColumnScan {
    columns: Columns,
    test: Test,
    /// Which blocks can match, when the column's spans tell.
    bounds: Option<Bounds>,
    max_doc: DocId,
    boost: Score,
    /// The matches found in `start..end` from the last block read, in order.
    found: Vec<DocId>,
    position: usize,
    /// Where the next block starts.
    end: DocId,
    doc: DocId,
}

impl ColumnScan {
    /// Positioned on the first match.
    pub fn new(
        columns: Columns,
        test: Test,
        bounds: Option<Bounds>,
        max_doc: DocId,
        boost: Score,
    ) -> Self {
        let test = texts::in_segment(&columns, test);
        let mut scan = Self {
            columns,
            test,
            bounds,
            max_doc,
            boost,
            found: Vec::new(),
            position: 0,
            end: 0,
            doc: 0,
        };
        scan.read_from(0, BLOCK);
        scan
    }

    /// Reads blocks from `start`, the first `size` documents long and each next one twice as long up to [`BLOCK`],
    /// until one holds a match, and stands on its first; `TERMINATED` past the end.
    fn read_from(&mut self, start: DocId, size: DocId) -> DocId {
        let (mut start, mut size) = (start, size);
        while start < self.max_doc {
            let mut end = start.saturating_add(size).min(self.max_doc);
            size = (size * 2).min(BLOCK);
            let mut whole = None;
            if let Some(bounds) = &self.bounds {
                // Blocks whose values all miss are skipped unread; a block whose values all match is taken whole.
                let candidate = bounds.next_candidate(start);
                if candidate >= self.max_doc {
                    break;
                }
                if candidate > start {
                    start = candidate;
                    end = start.saturating_add(size).min(self.max_doc);
                }
                whole = bounds
                    .whole(start)
                    .map(|block_end| block_end.min(self.max_doc));
            }
            self.found = if let Some(block_end) = whole {
                end = block_end;
                (start..end).collect()
            } else {
                match self.columns.by_value(start..end, &self.test) {
                    Some(found) => found,
                    None => (start..end)
                        .filter(|&doc| self.columns.any(doc, &self.test))
                        .collect(),
                }
            };
            self.end = end;
            if let Some(&first) = self.found.first() {
                self.position = 0;
                self.doc = first;
                return first;
            }
            start = end;
            if stop::now() {
                break;
            }
        }
        self.found.clear();
        self.position = 0;
        self.end = self.max_doc;
        self.doc = TERMINATED;
        TERMINATED
    }
}

impl DocSet for ColumnScan {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.position += 1;
        match self.found.get(self.position) {
            Some(&doc) => {
                self.doc = doc;
                doc
            }
            None => self.read_from(self.end, BLOCK),
        }
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        if target < self.end {
            self.position += gallop(&self.found[self.position..], target);
            return match self.found.get(self.position) {
                Some(&doc) => {
                    self.doc = doc;
                    doc
                }
                None => self.read_from(self.end, BLOCK),
            };
        }
        if target >= self.max_doc {
            return self.read_from(self.max_doc, BLOCK);
        }
        // Past the block: the target alone is checked first, as a conjunction mostly asks about its own matches.
        if self.columns.any(target, &self.test) {
            self.found.clear();
            self.found.push(target);
            self.position = 0;
            self.end = target + 1;
            self.doc = target;
            return target;
        }
        self.read_from(target + 1, PROBE)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    /// Unknown until read: as large as the segment, so that a conjunction leads with any sparser clause.
    fn size_hint(&self) -> u32 {
        self.max_doc
    }
}

impl Scorer for ColumnScan {
    fn score(&mut self) -> Score {
        self.boost
    }
}

/// How many of `docs` (in order) come before `target`, searched outward from the start: conjunctions mostly seek a
/// few documents ahead, where a binary search over the whole block would cost more.
fn gallop(docs: &[DocId], target: DocId) -> usize {
    let mut step = 1;
    let mut low = 0;
    while low + step < docs.len() && docs[low + step] < target {
        low += step;
        step *= 2;
    }
    let high = (low + step + 1).min(docs.len());
    low + docs[low..high].partition_point(|&doc| doc < target)
}

#[cfg(test)]
mod tests;
