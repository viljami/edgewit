//! What a shard does with the states of its aggregations once a search has run and before it sends them on.

use std::sync::Arc;

use super::{
    Agg, empty_terms, joined, late, leaves, plan::Plan, sample, scripted, significant::background,
    state::State,
};
use crate::{
    breaker::Charge,
    catalog::IndexMeta,
    error::IndexError,
    search::{compile::Context, query::Query},
};

/// The shard that ran the search.
#[derive(Clone, Copy)]
pub struct Shard<'a> {
    pub meta: &'a IndexMeta,
    pub ctx: &'a Context<'a>,
    /// Where the documents of each segment start in the order they were written in.
    pub bases: &'a Arc<Vec<u64>>,
    pub charge: &'a Arc<Charge>,
    /// What the documents that may show match: a role's or an alias's filter.
    pub visible: Option<&'a Query>,
    /// Whether its buckets become the answer as they are: no other shard has a part in them, and none of them become one.
    pub is_alone: bool,
}

/// Finishes `states`, those that the shard collected for `aggs`.
///
/// # Errors
///
/// Those of the queries of `aggs` and of `visible`, and any tantivy failure.
pub fn finish(
    aggs: &[Agg],
    plans: &[Plan],
    states: &mut [State],
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    late::settle(aggs, plans, states, shard)?;
    joined::settle(aggs, plans, vec![&mut *states], shard)?;
    leaves::settle(aggs, plans, vec![&mut *states], shard)?;
    empty_terms::fill(aggs, plans, states, shard.ctx, shard.visible)?;
    background::settle(aggs, plans, states, shard.ctx, shard.visible)?;
    sample::settle(aggs, plans, states, shard)?;
    scripted::settle(aggs, plans, states)
}
