//! `_forcemerge`: merging a shard's segments down to a number; and ending every merge of a copy that is replaced.

use std::io;

use super::Store;

impl Store {
    /// Drops the writes since the last commit and waits for the writer's threads and merges to end, so nothing writes
    /// to the index's files any more.
    pub fn abandon(&mut self) {
        if let Some(writer) = self.writer.take()
            && let Err(err) = writer.wait_merging_threads()
        {
            tracing::debug!("a writer of a replaced shard copy failed: {err}");
        }
    }

    /// Merges the committed segments into at most `max_segments` (at least one), each new segment from neighbouring
    /// old ones, then commits with `next_seq_no`, as the last commit recorded. Answers the segments left.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn force_merge(&mut self, max_segments: usize, next_seq_no: u64) -> io::Result<usize> {
        let ids = self
            .index
            .searchable_segment_ids()
            .map_err(io::Error::other)?;
        let max_segments = max_segments.max(1);
        if ids.len() <= max_segments {
            return Ok(ids.len());
        }
        let per_group = ids.len().div_ceil(max_segments);
        let writer = self.writer()?;
        for group in ids.chunks(per_group).filter(|group| group.len() > 1) {
            writer.merge(group).wait().map_err(io::Error::other)?;
        }
        self.commit_anyway(next_seq_no)?;
        self.index
            .searchable_segment_ids()
            .map(|ids| ids.len())
            .map_err(io::Error::other)
    }
}
