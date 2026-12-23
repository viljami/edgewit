//! OpenSearch's check of the paths a `terms` aggregation orders its buckets by.

use crate::{
    aggs::{
        extended,
        measure::parts,
        request::{Agg, AggKind, Measures, Metric, Order},
    },
    error::{ErrorKind, IndexError},
};

/// Refuses an order that does not lead to one number of `aggs`, the aggregations of a bucket.
///
/// # Errors
///
/// OpenSearch's `aggregation_execution_exception`.
pub fn check(aggs: &[Agg], order: &[Order]) -> Result<(), IndexError> {
    for entry in order {
        let Order::Metric { path, .. } = entry else {
            continue;
        };
        if let Some(why) = wrong(aggs, path) {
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

const NOT_SINGLE: &str = "Buckets can only be sorted on a sub-aggregator path that is built out of zero or more \
                          single-bucket aggregations within the path and a final single-bucket or a metrics \
                          aggregation at the path end.";

/// What is wrong with `path` among `aggs`.
fn wrong(aggs: &[Agg], path: &str) -> Option<String> {
    let mut aggs = aggs;
    let mut steps = path.split('>').peekable();
    while let Some(step) = steps.next() {
        let is_last = steps.peek().is_none();
        if is_last && step == "_count" && step != path {
            return None;
        }
        let (name, key) = if is_last { parts(step) } else { (step, None) };
        let found = aggs
            .iter()
            .find(|agg| agg.name == name && !matches!(agg.kind, AggKind::Pipeline(_)));
        let Some(agg) = found else {
            return Some(format!(
                "The provided aggregation [{step}] either does not exist, or is a pipeline aggregation and cannot be \
                 used to sort the buckets."
            ));
        };
        if is_last {
            return wrong_end(agg, key);
        }
        if !agg.kind.is_single() {
            return Some(format!("{NOT_SINGLE} [{name}] is not single-bucket."));
        }
        aggs = &agg.subs;
    }
    None
}

/// What is wrong with ordering by the value `key` of `agg`.
fn wrong_end(agg: &Agg, key: Option<&str>) -> Option<String> {
    let name = &agg.name;
    if agg.kind.is_single() {
        let is_known = matches!(key, None | Some("doc_count" | "key"));
        return (!is_known).then(|| {
            format!(
                "Ordering on a single-bucket aggregation can only be done on its doc_count. Either drop the key (a la \
                 \"{name}\") or change it to \"doc_count\" (a la \"{name}.doc_count\") or \"key\"."
            )
        });
    }
    match (agg.kind.measures(), key) {
        (Measures::None, _) => Some(NOT_SINGLE.to_owned()),
        (Measures::One, None | Some("value")) => None,
        (Measures::One, Some(_)) => Some(format!(
            "Ordering on a single-value metrics aggregation can only be done on its value. Either drop the key (a la \
             \"{name}\") or change it to \"value\" (a la \"{name}.value\")"
        )),
        (Measures::Several, None) => Some(
            "When ordering on a multi-value metrics aggregation a metric name must be specified."
                .to_owned(),
        ),
        (Measures::Several, Some(key)) => (!is_metric(&agg.kind, key)).then(|| {
            format!("Unknown metric name [{key}] on multi-value metrics aggregation [{name}]")
        }),
    }
}

/// Whether `key` is one of the values of an aggregation with several.
fn is_metric(kind: &AggKind, key: &str) -> bool {
    match kind {
        AggKind::Percentiles { of, .. } => key
            .parse::<f64>()
            .is_ok_and(|key| of.iter().any(|of| of.total_cmp(&key).is_eq())),
        AggKind::Metric(metric) => {
            matches!(key, "count" | "min" | "max" | "avg" | "sum")
                || *metric == Metric::ExtendedStats
                    && extended::value(key, 1.0, 0.0, 0.0, None).is_some()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
