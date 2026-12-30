//! Aggregations in `_search` (spec §5 v1 list, ADR 0009): bucket `terms`, `histogram`, `date_histogram` and
//! `range`; metric `avg`, `min`, `max`, `sum`, `stats`, `value_count`, `percentiles` and `cardinality`; nested to
//! any depth. They read the `_fields` columns of the documents a query matches, shard by shard, and reduce the
//! shards' states as OpenSearch's coordinating node does.
//! <https://docs.opensearch.org/3.10/aggregations/>

pub mod adjacency;
pub mod auto_dates;
pub mod block;
pub mod body;
pub mod calendar;
pub mod clocks;
pub mod collect;
pub mod composite;
pub mod computed;
pub mod decimal;
pub mod digests;
pub mod distinct;
pub mod empty_terms;
pub mod extended;
pub mod filter;
pub mod filters;
pub mod finish;
pub mod geo_distance;
pub mod grid;
pub mod hdr;
pub mod histogram;
pub mod include;
pub mod ip_range;
pub mod joined;
pub mod kahan;
pub mod keyed;
pub mod late;
pub mod leaves;
pub mod limit;
pub mod marks;
pub mod matrix;
pub mod measure;
pub mod meta;
pub mod multi_terms;
pub mod nested;
pub mod number_script;
pub mod objects;
pub mod order;
pub mod pipeline;
pub mod plan;
pub mod points;
pub mod rare_terms;
pub mod reader;
pub mod render;
pub mod request;
pub mod sample;
pub mod scripted;
pub mod significant;
pub mod state;
pub mod tally;
pub mod tdigest;
pub mod terms;
pub mod top_hits;
pub mod usage;
pub mod value_type;
pub mod values;
pub mod varied;
pub mod weighted;
pub mod weights;
pub mod zone;

use serde_json::{Map, Value};

pub use collect::Aggregating;
pub use render::fill::{max_buckets, set_max_buckets, with_max_buckets};
pub use request::{Agg, parse};

use crate::{
    breaker::Charge,
    error::{ErrorKind, IndexError},
    stop,
};
use plan::Plan;
use request::AggKind;
use state::State;

/// Whether any of `aggs`, or of those inside them, makes several of its buckets one after its shards have run.
#[must_use]
pub fn merges_buckets(aggs: &[Agg]) -> bool {
    aggs.iter().any(|agg| {
        matches!(agg.kind, AggKind::AutoDates(_) | AggKind::Varied(_)) || merges_buckets(&agg.subs)
    })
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

    /// Takes the states of the search's only shard, which are the result as they stand.
    pub fn only(&mut self, plans: Vec<Plan>, states: Vec<State>) {
        self.states = states;
        self.plans = Some(plans);
    }

    /// Adds one shard's states, unless the search has no time left to show them.
    ///
    /// # Errors
    ///
    /// `circuit_breaking_exception` when the states pass the memory searches may use, and `illegal_state_exception` for
    /// the states of a node of an older release, which left some out.
    pub fn add(
        &mut self,
        plans: Vec<Plan>,
        states: Vec<State>,
        charge: &Charge,
    ) -> Result<(), IndexError> {
        if !State::fit(&states, self.aggs) {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                "a node of an older release cannot run one of the aggregations; upgrade every node",
            ));
        }
        if !stop::shown() {
            for ((state, shard), agg) in self.states.iter_mut().zip(states).zip(self.aggs) {
                state.merge(shard, agg);
            }
        }
        match &mut self.plans {
            Some(kept) => {
                for ((kept, agg), plan) in kept.iter_mut().zip(self.aggs).zip(plans) {
                    kept.settle(agg, plan);
                }
            }
            None => self.plans = Some(plans),
        }
        charge.check("<reduce_aggs>")
    }

    /// The `aggregations` object, and the plans that say how it shows its values.
    ///
    /// # Errors
    ///
    /// `too_many_buckets_exception` when the buckets pass `search.max_buckets`, `circuit_breaking_exception` when they
    /// pass the memory searches may use.
    pub fn finish(self, charge: &Charge) -> Result<(Map<String, Value>, Vec<Plan>), IndexError> {
        let (mut plans, mut states) = (self.plans.unwrap_or_default(), self.states);
        let shown = weights::settle(self.aggs, &mut plans, &mut states);
        let aggs = shown.as_deref().unwrap_or(self.aggs);
        let mut rendered = render::render(aggs, &plans, states, charge)?;
        limit::check(aggs, &rendered)?;
        meta::add(aggs, &mut rendered);
        Ok((rendered, plans))
    }
}

#[cfg(test)]
mod tests;
