//! `_forcemerge` on a shard, and its segments as `_cat/segments` lists them.

use std::io;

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
        let next_seq_no = inner.next_seq_no;
        inner.store.force_merge(max_segments, next_seq_no)
    }
}

/// One segment of a shard's last refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

impl Shard {
    /// The segments of the last refresh, in the order they were written.
    ///
    /// # Errors
    ///
    /// When a segment's size cannot be read.
    pub fn segments(&self) -> io::Result<Vec<Segment>> {
        self.searcher()
            .segment_readers()
            .iter()
            .map(|reader| {
                Ok(Segment {
                    docs: u64::from(reader.num_docs()),
                    deleted: u64::from(reader.num_deleted_docs()),
                    bytes: reader.space_usage()?.total().get_bytes(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
