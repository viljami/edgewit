//! The rendered buckets of an aggregation as a list, whether they show as one or by key.

use serde_json::{Map, Value};

use super::PLACE;
use crate::aggs::{
    render::java_double,
    request::{Agg, AggKind},
};

/// A rendered bucket, with its key when the buckets show by key.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub name: Option<String>,
    pub bucket: Map<String, Value>,
}

impl Row {
    pub fn all(buckets: Value) -> Vec<Self> {
        let row = |name, bucket| match bucket {
            Value::Object(bucket) => Some(Self { name, bucket }),
            _ => None,
        };
        match buckets {
            Value::Array(buckets) => buckets
                .into_iter()
                .filter_map(|bucket| row(None, bucket))
                .collect(),
            Value::Object(buckets) => {
                let rows = buckets.into_iter();
                let rows = rows.filter_map(|(name, bucket)| row(Some(name), bucket));
                let place = |mut row: Self| (row.bucket.remove(PLACE), row);
                let mut rows: Vec<_> = rows.map(place).collect();
                rows.sort_by_key(|(place, _)| place.as_ref().and_then(Value::as_u64));
                rows.into_iter().map(|(_, row)| row).collect()
            }
            _ => Vec::new(),
        }
    }

    pub fn shown(rows: Vec<Self>, is_keyed: bool) -> Value {
        if is_keyed {
            rows.into_iter()
                .map(|row| (row.name.unwrap_or_default(), Value::Object(row.bucket)))
                .collect::<Map<_, _>>()
                .into()
        } else {
            rows.into_iter()
                .map(|row| Value::Object(row.bucket))
                .collect::<Vec<_>>()
                .into()
        }
    }
}

/// The buckets in `result`, the result of a multi-bucket aggregation, each with its key as text.
pub(super) fn keyed(result: &Value) -> Vec<(String, &Map<String, Value>)> {
    match result.get("buckets") {
        Some(Value::Array(buckets)) => buckets
            .iter()
            .enumerate()
            .filter_map(|(at, bucket)| Some((at, bucket.as_object()?)))
            .map(|(at, bucket)| (text(at, bucket), bucket))
            .collect(),
        Some(Value::Object(buckets)) => buckets
            .iter()
            .filter_map(|(name, bucket)| Some((name.clone(), bucket.as_object()?)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The key of the bucket at place `at` as text; the buckets of an anonymous `filters` have their place.
fn text(at: usize, bucket: &Map<String, Value>) -> String {
    match bucket.get("key_as_string").or_else(|| bucket.get("key")) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) if number.is_f64() => {
            java_double(number.as_f64().unwrap_or(f64::NAN))
        }
        Some(key) => key.to_string(),
        None => at.to_string(),
    }
}

/// The documents in a rendered bucket.
pub(super) fn count(bucket: &Map<String, Value>) -> f64 {
    let count = bucket.get("doc_count").and_then(Value::as_f64);
    count.unwrap_or(0.0)
}

/// Whether the buckets of `agg` have times as keys.
pub(super) fn has_dates(agg: &Agg) -> bool {
    matches!(
        agg.kind,
        AggKind::DateHistogram { .. } | AggKind::AutoDates(_)
    )
}
