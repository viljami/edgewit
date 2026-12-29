//! `_forcemerge`: merging a shard's segments down to a number; and ending every merge of a copy that is replaced.

use std::{io, sync::Arc};

use tantivy::index::SegmentMeta;

use super::{Store, ahead::Ahead};

impl Store {
    /// Drops the writes since the last commit and waits for the writer's threads and merges to end, so nothing writes
    /// to the index's files any more.
    pub fn abandon(&mut self) {
        self.ahead = Ahead::default();
        if let Some(writer) = self.writer.take()
            && let Err(err) = writer.wait_merging_threads()
        {
            tracing::debug!("a writer of a replaced shard copy failed: {err}");
        }
    }

    /// Merges the committed segments into at most `max_segments` (at least one), each new segment from neighbouring
    /// old ones, then commits with `next_seq_no`, as the last commit recorded. Merging into one segment also gives back
    /// the space of deleted documents, even when there is only one already. Answers the segments left.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn force_merge(&mut self, max_segments: usize, next_seq_no: u64) -> io::Result<usize> {
        let segments = self
            .index
            .searchable_segment_metas()
            .map_err(io::Error::other)?;
        let max_segments = max_segments.max(1);
        let has_deletes = segments.iter().any(SegmentMeta::has_deletes);
        let rewrite = max_segments == 1 && has_deletes;
        if segments.len() <= max_segments && !rewrite {
            return Ok(segments.len());
        }
        let ids: Vec<_> = segments.iter().map(SegmentMeta::id).collect();
        let per_group = ids.len().div_ceil(max_segments);
        let work = Arc::clone(&self.work);
        for group in segments
            .chunks(per_group)
            .filter(|group| group.len() > 1 || rewrite)
        {
            work.reads(group.iter(), &self.dir());
        }
        // Their files are kept for as long as these are.
        drop(segments);
        let writer = self.writer()?;
        for group in ids
            .chunks(per_group)
            .filter(|group| group.len() > 1 || rewrite)
        {
            let _running = work.merges.begin();
            writer.merge(group).wait().map_err(io::Error::other)?;
        }
        self.commit_anyway(next_seq_no)?;
        self.index
            .searchable_segment_ids()
            .map(|ids| ids.len())
            .map_err(io::Error::other)
    }
}
