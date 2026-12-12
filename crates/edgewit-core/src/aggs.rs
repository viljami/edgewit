//! Aggregations in `_search` (spec §5 v1 list, ADR 0009): bucket `terms`, `histogram`, `date_histogram` and
//! `range`; metric `avg`, `min`, `max`, `sum`, `stats`, `value_count`, `percentiles` and `cardinality`; nested to
//! any depth. They read the `_fields` columns of the documents a query matches, shard by shard, and reduce the
//! shards' states as OpenSearch's coordinating node does.
//! <https://docs.opensearch.org/3.10/aggregations/>

pub mod body;
pub mod calendar;
pub mod plan;
pub mod render;
pub mod request;
pub mod state;
pub mod tdigest;
pub mod values;

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use tantivy::{
    DocId, Score, Searcher, SegmentOrdinal, SegmentReader,
    collector::{Collector, SegmentCollector},
};

pub use request::{Agg, parse};

use crate::search::column::Columns;
use plan::Plan;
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
    let paths = plan::paths(plans);
    for (segment, docs) in matching {
        let reader = searcher.segment_reader(*segment);
        let mut columns = BTreeMap::new();
        for path in &paths {
            columns.insert(path.clone(), Columns::open(reader, path)?);
        }
        for doc in docs {
            state::collect(aggs, plans, &mut states, &columns, *doc);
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
    #[must_use]
    pub fn finish(self) -> Map<String, Value> {
        render::render(self.aggs, &self.plans.unwrap_or_default(), self.states)
    }
}

#[cfg(test)]
mod tests;
