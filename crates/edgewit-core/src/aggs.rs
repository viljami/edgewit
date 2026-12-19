//! Aggregations in `_search` (spec §5 v1 list, ADR 0009): bucket `terms`, `histogram`, `date_histogram` and
//! `range`; metric `avg`, `min`, `max`, `sum`, `stats`, `value_count`, `percentiles` and `cardinality`; nested to
//! any depth. They read the `_fields` columns of the documents a query matches, shard by shard, and reduce the
//! shards' states as OpenSearch's coordinating node does.
//! <https://docs.opensearch.org/3.10/aggregations/>

pub mod block;
pub mod body;
pub mod calendar;
pub mod collect;
pub mod composite;
pub mod distinct;
pub mod extended;
pub mod filters;
pub mod keyed;
pub mod meta;
pub mod moving;
pub mod multi_terms;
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

pub use collect::Aggregating;
pub use render::fill::{max_buckets, set_max_buckets};
pub use request::{Agg, parse};

use crate::error::IndexError;
use plan::Plan;
use state::State;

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
