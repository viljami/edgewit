//! What a store does besides taking writes: its commits, and the merges of its segments.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use tantivy::{
    IndexWriter,
    index::{SegmentComponent, SegmentMeta},
    indexer::{LogMergePolicy, MergeCandidate, MergePolicy},
};

use super::queue::Queued;
use crate::shard::counters::timed::{Timed, Times};

/// The files of a segment.
const PARTS: [SegmentComponent; 7] = [
    SegmentComponent::Postings,
    SegmentComponent::Positions,
    SegmentComponent::Terms,
    SegmentComponent::Store,
    SegmentComponent::FastFields,
    SegmentComponent::FieldNorms,
    SegmentComponent::Delete,
];

/// The commits and merges since the store was opened.
#[derive(Debug, Default)]
pub struct Work {
    pub commits: Timed,
    pub merges: Timed,
    merged_docs: AtomicU64,
    merged_bytes: AtomicU64,
}

/// A copy of the counts of merges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Merges {
    pub times: Times,
    pub docs: u64,
    pub bytes: u64,
}

impl Work {
    #[must_use]
    pub fn merges(&self) -> Merges {
        Merges {
            times: self.merges.times(),
            docs: self.merged_docs.load(Ordering::Relaxed),
            bytes: self.merged_bytes.load(Ordering::Relaxed),
        }
    }

    /// Waits for the merges of `writer`, which ends.
    pub(super) fn wait(&self, writer: IndexWriter<Queued>) -> io::Result<()> {
        let since = Instant::now();
        let before = self.merges.times().total;
        writer.wait_merging_threads().map_err(io::Error::other)?;
        if self.merges.times().total > before {
            self.merges.add(0, since.elapsed());
        }
        Ok(())
    }

    /// Counts what a merge of `segments`, whose files are in `dir`, reads.
    pub(super) fn reads<'a>(&self, segments: impl Iterator<Item = &'a SegmentMeta>, dir: &Path) {
        for segment in segments {
            self.merged_docs
                .fetch_add(segment.num_docs().into(), Ordering::Relaxed);
            let files = PARTS.map(|part| dir.join(segment.relative_path(part)));
            let sizes = files.iter().filter_map(|file| file.metadata().ok());
            let bytes = sizes.map(|size| size.len()).sum();
            self.merged_bytes.fetch_add(bytes, Ordering::Relaxed);
        }
    }
}

/// The merges that tantivy chooses by itself, counted.
#[derive(Debug)]
pub(super) struct Watched {
    pub work: Arc<Work>,
    pub dir: PathBuf,
    pub by: LogMergePolicy,
}

impl MergePolicy for Watched {
    fn compute_merge_candidates(&self, segments: &[SegmentMeta]) -> Vec<MergeCandidate> {
        let found = self.by.compute_merge_candidates(segments);
        for MergeCandidate(ids) in &found {
            let read = segments
                .iter()
                .filter(|segment| ids.contains(&segment.id()));
            self.work.reads(read, &self.dir);
            // Whoever waits for the merges adds the time.
            self.work.merges.add(1, Duration::ZERO);
        }
        found
    }
}
