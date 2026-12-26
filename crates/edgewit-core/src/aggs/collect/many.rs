//! One segment's aggregations for the documents of many buckets at once.

use std::sync::Arc;

use tantivy::DocId;

use super::{Block, SegmentAggregating};
use crate::{
    aggs::{
        block::{self, BLOCK},
        objects,
        sample::Scored,
        state::State,
    },
    error::IndexError,
    stop,
};

/// One segment for aggregations inside many buckets, whose states are elsewhere.
pub struct Many(SegmentAggregating);

impl Many {
    pub(super) const fn new(open: SegmentAggregating) -> Self {
        Self(open)
    }

    /// How many documents a block of [`Self::take`] should have at most: few when their objects are read for it.
    #[must_use]
    pub const fn most(&self) -> usize {
        if self.0.objects.is_some() {
            BLOCK
        } else {
            usize::MAX
        }
    }

    /// Takes `docs`, a block in order, for [`Self::add_to`] to share out. What the aggregations read of a segment, such
    /// as the matches of a `filter`, they read in order: each block has later documents than the one before. No query
    /// scored them.
    ///
    /// # Errors
    ///
    /// The memory limit's, and any failure reading objects.
    pub fn take(&mut self, docs: &[DocId]) -> Result<(), IndexError> {
        let open = &mut self.0;
        objects::forget(&mut open.readers);
        let scored = open.scores.as_ref().map(|(_, base)| {
            Arc::new(Scored {
                docs: docs.to_vec(),
                scores: vec![1.0; docs.len()],
                base: *base,
            })
        });
        let block = Block {
            aggs: &open.aggs,
            plans: &open.plans,
            objects: open.objects.as_ref(),
            docs,
            scored: scored.as_ref(),
        };
        block.prepare(&mut open.readers)
    }

    /// Adds `docs`, in order and some of the block, to `states`, those of one bucket.
    ///
    /// # Errors
    ///
    /// The memory limit's.
    pub fn add_to(&mut self, states: &mut [State], docs: &[DocId]) -> Result<(), IndexError> {
        let open = &mut self.0;
        for docs in docs.chunks(BLOCK) {
            if stop::late() {
                break;
            }
            block::collect(&open.aggs, &open.plans, &mut open.readers, states, docs);
            open.charge.check("aggregations")?;
        }
        Ok(())
    }
}
