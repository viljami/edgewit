//! `search.max_buckets`: the most buckets one response may show, all aggregations and levels together.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use serde_json::{Map, Value};

use super::{Agg, composite, max_buckets};
use crate::error::IndexError;

/// Checks the buckets of `rendered`, the results of `aggs`. The chain a `composite` or `multi_terms` runs as is left out:
/// its buckets are counted once [`composite::collapse`] has cut them to the size asked for.
///
/// # Errors
///
/// OpenSearch's `too_many_buckets_exception` past the limit.
pub fn check(aggs: &[Agg], rendered: &Map<String, Value>) -> Result<(), IndexError> {
    let limit = max_buckets();
    if count(aggs, rendered) > limit {
        return Err(IndexError::too_many_buckets(limit, limit + 1));
    }
    Ok(())
}

fn count(aggs: &[Agg], rendered: &Map<String, Value>) -> usize {
    aggs.iter()
        .filter(|agg| !composite::is_chain(agg))
        .map(|agg| {
            let subs = composite::subs_of(aggs, agg);
            match rendered
                .get(&agg.name)
                .and_then(|value| value.get("buckets"))
            {
                Some(Value::Array(buckets)) => below(subs, buckets.iter()),
                Some(Value::Object(buckets)) => below(subs, buckets.values()),
                _ => 0,
            }
        })
        .sum()
}

/// `buckets`, and those of the sub-aggregations `subs` inside them.
fn below<'a>(subs: &[Agg], buckets: impl ExactSizeIterator<Item = &'a Value>) -> usize {
    let own = buckets.len();
    if subs.is_empty() {
        return own;
    }
    own + buckets
        .filter_map(Value::as_object)
        .map(|bucket| count(subs, bucket))
        .sum::<usize>()
}

#[cfg(test)]
mod tests;
