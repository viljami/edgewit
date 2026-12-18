//! An aggregation's `meta`: OpenSearch shows it, as given, in the aggregation's result (OpenSearch Dashboards'
//! Timeline reads it to walk the result).
//! <https://docs.opensearch.org/3.10/aggregations/>

use serde_json::{Map, Value};

use super::request::Agg;

/// Adds each aggregation's `meta` to its result in `rendered`, in every bucket of the aggregations above it.
pub fn add(aggs: &[Agg], rendered: &mut Map<String, Value>) {
    for agg in aggs {
        let Some(Value::Object(result)) = rendered.get_mut(&agg.name) else {
            continue;
        };
        if let Some(meta) = &agg.meta {
            result.insert("meta".into(), meta.clone());
        }
        if agg.subs.is_empty() {
            continue;
        }
        match result.get_mut("buckets") {
            Some(Value::Array(buckets)) => buckets
                .iter_mut()
                .for_each(|bucket| into(&agg.subs, bucket)),
            Some(Value::Object(buckets)) => buckets
                .values_mut()
                .for_each(|bucket| into(&agg.subs, bucket)),
            _ => add(&agg.subs, result),
        }
    }
}

fn into(aggs: &[Agg], bucket: &mut Value) {
    if let Value::Object(bucket) = bucket {
        add(aggs, bucket);
    }
}
