//! OpenSearch's check of the paths a `terms` aggregation orders its buckets by.

use crate::{
    aggs::request::{Agg, Order},
    error::{ErrorKind, IndexError},
};

/// Refuses an order on an aggregation that does not exist or has no single value.
///
/// # Errors
///
/// OpenSearch's `aggregation_execution_exception`.
pub fn check(agg: &Agg, order: &[Order]) -> Result<(), IndexError> {
    for entry in order {
        let Order::Metric { path, .. } = entry else {
            continue;
        };
        if let Some(why) = wrong(&agg.subs, path) {
            let cause = IndexError::illegal_argument(why);
            return Err(IndexError::of(
                ErrorKind::AggregationExecutionException,
                format!("Invalid aggregation order path [{path}]. {}", cause.reason),
            )
            .with_caused_by(cause));
        }
    }
    Ok(())
}

/// What is wrong with `path` among `aggs`, the aggregations of a bucket.
fn wrong(aggs: &[Agg], path: &str) -> Option<String> {
    let mut aggs = aggs;
    let mut steps = path.split('>').peekable();
    while let Some(step) = steps.next() {
        let is_last = steps.peek().is_none();
        if is_last && step == "_count" && step != path {
            return None;
        }
        let name = step.split(['.', '[']).next().unwrap_or_default();
        let found = aggs.iter().find(|agg| agg.name == step || agg.name == name);
        let Some(agg) = found else {
            return Some(format!(
                "The provided aggregation [{name}] either does not exist, or is a pipeline aggregation and cannot be \
                 used to sort the buckets."
            ));
        };
        if agg.kind.has_buckets() && !agg.kind.is_single() {
            let what = "Buckets can only be sorted on a sub-aggregator path that is built out of zero or more \
                        single-bucket aggregations within the path and a final single-bucket or a metrics aggregation \
                        at the path end.";
            return Some(if is_last {
                what.to_owned()
            } else {
                format!("{what} [{name}] is not single-bucket.")
            });
        }
        aggs = &agg.subs;
    }
    None
}

#[cfg(test)]
mod tests;
