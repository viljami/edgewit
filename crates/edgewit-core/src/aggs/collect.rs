//! The collector that aggregates a shard's matches as the query finds them: each segment's matches go to the
//! aggregations a block of [`BLOCK`] at a time, segment after segment in order, so no list of every match is built
//! first. A search over millions of documents keeps one block in memory instead of four bytes per match, and the
//! states see the same documents in the same blocks and order as before, so sums and digests come out the same.

use std::sync::{Arc, Mutex, PoisonError};

use tantivy::{
    DocId, Score, SegmentOrdinal, SegmentReader,
    collector::{Collector, SegmentCollector},
    query::Weight,
};

use super::{
    Agg,
    block::{self, BLOCK},
    plan::Plan,
    reader::Reader,
    state::State,
};

/// Aggregates the matches into one shard's states, and counts them. A clone shares the states.
#[derive(Clone)]
pub struct Aggregating {
    aggs: Arc<[Agg]>,
    plans: Arc<[Plan]>,
    states: Arc<Mutex<Vec<State>>>,
}

impl Aggregating {
    #[must_use]
    pub fn new(aggs: &[Agg], plans: &[Plan]) -> Self {
        Self {
            aggs: Arc::from(aggs),
            plans: Arc::from(plans),
            states: Arc::new(Mutex::new(State::all(aggs, true))),
        }
    }

    /// The shard's states, once the search has run.
    #[must_use]
    pub fn states(&self) -> Vec<State> {
        std::mem::take(&mut *self.states.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// One segment's aggregation: its column readers and the block of matches not yet added.
pub struct SegmentAggregating {
    aggs: Arc<[Agg]>,
    plans: Arc<[Plan]>,
    states: Arc<Mutex<Vec<State>>>,
    readers: Vec<Reader>,
    docs: Vec<DocId>,
    count: u64,
}

impl SegmentAggregating {
    /// Takes `found`, matches in order, copying them into the block a run at a time.
    fn add(&mut self, mut found: &[DocId]) {
        while !found.is_empty() {
            let take = (BLOCK - self.docs.len()).min(found.len());
            self.docs.extend_from_slice(&found[..take]);
            self.count += u64::try_from(take).unwrap_or(u64::MAX);
            found = &found[take..];
            if self.docs.len() == BLOCK {
                self.flush();
            }
        }
    }

    /// Adds the block of matches held to the states.
    fn flush(&mut self) {
        if self.docs.is_empty() {
            return;
        }
        let mut states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        block::collect(
            &self.aggs,
            &self.plans,
            &mut self.readers,
            &mut states,
            &self.docs,
        );
        self.docs.clear();
    }
}

impl Collector for Aggregating {
    /// How many documents matched.
    type Fruit = u64;
    type Child = SegmentAggregating;

    fn for_segment(
        &self,
        segment: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<SegmentAggregating> {
        Ok(SegmentAggregating {
            aggs: Arc::clone(&self.aggs),
            plans: Arc::clone(&self.plans),
            states: Arc::clone(&self.states),
            readers: Reader::open(&self.aggs, &self.plans, reader, segment)?,
            docs: Vec::with_capacity(BLOCK),
            count: 0,
        })
    }

    fn requires_scoring(&self) -> bool {
        false
    }

    /// Takes the matches a block at a time, as the query finds them, rather than one call per document.
    fn collect_segment(
        &self,
        weight: &dyn Weight,
        segment: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<u64> {
        let mut child = self.for_segment(segment, reader)?;
        match reader.alive_bitset() {
            None => weight.for_each_no_score(reader, &mut |found| child.add(found))?,
            Some(alive) => weight.for_each_no_score(reader, &mut |found| {
                for &doc in found {
                    if alive.is_alive(doc) {
                        child.collect(doc, 0.0);
                    }
                }
            })?,
        }
        Ok(child.harvest())
    }

    fn merge_fruits(&self, counts: Vec<u64>) -> tantivy::Result<u64> {
        Ok(counts.iter().sum())
    }
}

impl SegmentCollector for SegmentAggregating {
    type Fruit = u64;

    fn collect(&mut self, doc: DocId, _: Score) {
        self.add(&[doc]);
    }

    fn harvest(mut self) -> u64 {
        self.flush();
        self.count
    }
}
