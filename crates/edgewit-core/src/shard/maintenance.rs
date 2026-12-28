//! `_forcemerge` on a shard, expiry by date (ADR 0012), and its segments as `_cat/segments` lists them.

use std::io;

use serde::{Deserialize, Serialize};

use super::Shard;

impl Shard {
    /// Commits every write so far, then merges the shard's segments down to at most `max_segments`. Searchers opened
    /// before, such as a scroll's, keep reading the old segments. Answers the segments left.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn force_merge(&self, max_segments: usize) -> io::Result<usize> {
        self.refresh()?;
        let mut inner = self.lock();
        if inner.discarded {
            return Ok(0);
        }
        let next_seq_no = inner.next_seq_no;
        inner.store.force_merge(max_segments, next_seq_no)
    }

    /// Deletes every document whose `field` dates are all before `cutoff_ms` (ADR 0012): commits pending writes, so
    /// they count too, then deletes and commits again when anything expired. Returns how many documents expired.
    /// Expiry takes no WAL record and no `_seq_no`: a crash before the commit loses nothing the next sweep would not
    /// delete again.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn expire(&self, field: &str, cutoff_ms: i64) -> io::Result<u64> {
        let mut inner = self.lock();
        if inner.discarded {
            return Ok(0);
        }
        inner.commit()?;
        let expired = inner.store.expire(field, cutoff_ms)?;
        if expired > 0 {
            let next_seq_no = inner.next_seq_no;
            inner.store.commit(next_seq_no)?;
        }
        Ok(expired)
    }
}

/// One segment of a shard's last refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub docs: u64,
    pub deleted: u64,
    pub bytes: u64,
}

/// The version of the index format segments are written in: tantivy's.
#[must_use]
pub fn segment_version() -> String {
    // `tantivy v0.27.0, index_format v7, …`
    tantivy::version_string()
        .split_whitespace()
        .nth(1)
        .map_or_else(String::new, |version| {
            version
                .trim_start_matches('v')
                .trim_end_matches(',')
                .to_owned()
        })
}

impl Segment {
    /// The segments that `searcher` reads, in the order they were written.
    ///
    /// # Errors
    ///
    /// When a segment's size cannot be read.
    pub fn all(searcher: &tantivy::Searcher) -> io::Result<Vec<Self>> {
        let readers = searcher.segment_readers().iter();
        readers
            .map(|reader| {
                Ok(Self {
                    docs: u64::from(reader.num_docs()),
                    deleted: u64::from(reader.num_deleted_docs()),
                    bytes: reader.space_usage()?.total().get_bytes(),
                })
            })
            .collect()
    }
}

impl Shard {
    /// The segments of the last refresh, in the order they were written.
    ///
    /// # Errors
    ///
    /// When a segment's size cannot be read.
    pub fn segments(&self) -> io::Result<Vec<Segment>> {
        Segment::all(&self.searcher())
    }
}

#[cfg(test)]
mod tests;
