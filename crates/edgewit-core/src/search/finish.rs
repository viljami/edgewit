//! The end of a search on one node: its aggregations as the response shows them.

use serde_json::{Map, Value};

use super::{Target, request::SearchRequest};
use crate::{
    aggs::{self, Reduction},
    breaker::Charge,
    error::IndexError,
};

/// The `aggregations` object, with the `top_hits` that run after the buckets are known (T-153).
///
/// # Errors
///
/// Those of [`Reduction::finish`], `too_many_buckets_exception` for a composite's buckets, and those of [`aggs::pipeline::run`].
pub(super) fn finish(
    targets: &[Target],
    request: &SearchRequest,
    aggregated: Option<Reduction<'_>>,
    charge: &Charge,
) -> Result<Option<Map<String, Value>>, IndexError> {
    let Some((mut rendered, plans)) = aggregated
        .map(|reduction| reduction.finish(charge))
        .transpose()?
    else {
        return Ok(None);
    };
    if let Some(aggs) = &request.aggs {
        aggs::top_hits::fill(targets, request, aggs, &mut rendered, charge)?;
        aggs::meta::add(aggs, &mut rendered);
        let first = targets.first().map_or("", |(meta, _)| meta.name.as_str());
        aggs::composite::collapse(aggs, &mut rendered).map_err(|err| err.on_shard(first))?;
        charge.check("composite")?;
        aggs::limit::check(aggs, &rendered)?;
        let scripts = targets.first().map(|(meta, _)| meta.scripts.clone());
        aggs::pipeline::run((aggs, &plans), &mut rendered, &scripts.unwrap_or_default())?;
    }
    Ok(Some(rendered))
}
