//! Aggregations in `_search` (spec §5 v1 list, ADR 0009): bucket `terms`, `histogram`, `date_histogram` and
//! `range`; metric `avg`, `min`, `max`, `sum`, `stats`, `value_count`, `percentiles` and `cardinality`; nested to
//! any depth. They read the `_fields` columns of the documents a query matches, shard by shard, and reduce the
//! shards' states as OpenSearch's coordinating node does.
//! <https://docs.opensearch.org/3.10/aggregations/>

pub mod block;
pub mod body;
pub mod calendar;
pub mod distinct;
pub mod extended;
pub mod filters;
pub mod keyed;
pub mod meta;
pub mod moving;
pub mod pipeline;
pub mod plan;
pub mod reader;
pub mod render;
pub mod request;
pub mod script;
pub mod state;
pub mod tdigest;
pub mod top_hits;
pub mod values;
pub mod zone;

use serde_json::{Map, Value};

use tantivy::{
    DocId, Score, Searcher, SegmentOrdinal, SegmentReader,
    collector::{Collector, SegmentCollector},
    query::Weight,
};

pub use request::{Agg, parse};

use crate::error::IndexError;
use plan::Plan;
use reader::Reader;
use state::State;

/// Collects the documents a query matches, segment by segment.
pub struct Matching;

/// One segment's matching documents.
pub struct SegmentMatching {
    segment: SegmentOrdinal,
    docs: Vec<DocId>,
}

impl Collector for Matching {
    type Fruit = Vec<(SegmentOrdinal, Vec<DocId>)>;
    type Child = SegmentMatching;

    fn for_segment(
        &self,
        segment: SegmentOrdinal,
        _: &SegmentReader,
    ) -> tantivy::Result<SegmentMatching> {
        Ok(SegmentMatching {
            segment,
            docs: Vec::new(),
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
    ) -> tantivy::Result<(SegmentOrdinal, Vec<DocId>)> {
        // Room for every live document up front: growing the list as matches come would copy it again and again.
        // Pages never written are never touched, so a few matches cost no more.
        let mut docs = Vec::with_capacity(usize::try_from(reader.num_docs()).unwrap_or(0));
        match reader.alive_bitset() {
            None => weight.for_each_no_score(reader, &mut |block| docs.extend_from_slice(block))?,
            Some(alive) => weight.for_each_no_score(reader, &mut |block| {
                docs.extend(block.iter().filter(|doc| alive.is_alive(**doc)));
            })?,
        }
        Ok((segment, docs))
    }

    fn merge_fruits(
        &self,
        fruits: Vec<(SegmentOrdinal, Vec<DocId>)>,
    ) -> tantivy::Result<Self::Fruit> {
        let mut fruits = fruits;
        fruits.sort_by_key(|(segment, _)| *segment);
        Ok(fruits)
    }
}

impl SegmentCollector for SegmentMatching {
    type Fruit = (SegmentOrdinal, Vec<DocId>);

    fn collect(&mut self, doc: DocId, _: Score) {
        self.docs.push(doc);
    }

    fn harvest(self) -> Self::Fruit {
        (self.segment, self.docs)
    }
}

/// One shard's states of `aggs` over the documents `matching` found.
///
/// # Errors
///
/// Any tantivy failure reading columns.
pub fn shard(
    aggs: &[Agg],
    plans: &[Plan],
    searcher: &Searcher,
    matching: &[(SegmentOrdinal, Vec<DocId>)],
) -> tantivy::Result<Vec<State>> {
    let mut states = State::all(aggs, true);
    for (segment, docs) in matching {
        let mut readers = Reader::open(aggs, plans, searcher.segment_reader(*segment), *segment)?;
        for docs in docs.chunks(block::BLOCK) {
            block::collect(aggs, plans, &mut readers, &mut states, docs);
        }
    }
    Ok(states)
}

/// The shards' states reduced into one, as OpenSearch's coordinating node does, in shard order.
pub struct Reduction<'a> {
    aggs: &'a [Agg],
    states: Vec<State>,
    /// The first shard's plans, which decide how values show.
    plans: Option<Vec<Plan>>,
}

impl<'a> Reduction<'a> {
    #[must_use]
    pub fn new(aggs: &'a [Agg]) -> Self {
        Self {
            aggs,
            states: State::all(aggs, false),
            plans: None,
        }
    }

    /// Adds one shard's states.
    pub fn add(&mut self, plans: Vec<Plan>, states: Vec<State>) {
        for ((state, shard), agg) in self.states.iter_mut().zip(states).zip(self.aggs) {
            state.merge(shard, agg);
        }
        self.plans.get_or_insert(plans);
    }

    /// The `aggregations` object.
    ///
    /// # Errors
    ///
    /// `too_many_buckets_exception` when the buckets would pass `search.max_buckets`.
    pub fn finish(self) -> Result<Map<String, Value>, IndexError> {
        let mut rendered = render::render(self.aggs, &self.plans.unwrap_or_default(), self.states)?;
        meta::add(self.aggs, &mut rendered);
        Ok(rendered)
    }
}

#[cfg(test)]
mod tests;
