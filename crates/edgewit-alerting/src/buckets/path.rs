//! `buckets_path` in the answer of a search: the number that it leads to in a bucket.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/#buckets-path-syntax>

use serde_json::{Number, Value};

/// The number at `path` in `bucket`: `_count`, `metric`, `metric.stat`, `percentiles[50.0]`, `agg>metric` or
/// `agg['key']>metric`; `None` when the bucket has no such aggregation, and for a gap 0 with `zeros` and `NaN` without.
///
/// # Errors
///
/// The path leads to something else.
pub fn number(bucket: &Value, path: &str, zeros: bool) -> Result<Option<f64>, String> {
    let mut at = bucket;
    let mut names = path.split('>').map(str::trim).peekable();
    while let Some(name) = names.next() {
        if names.peek().is_some() {
            match step(at, name) {
                Some(inner) => at = inner,
                None => return Ok(None),
            }
            continue;
        }
        let value = match last(at, name) {
            Some(value) if value.is_null() || value.is_number() => value.as_f64(),
            Some(_) => return Err(format!("[{path}] leads to no number in a bucket")),
            None if at.get(name).is_some() => {
                let why = format!("[{path}] leads to several numbers, or none, in a bucket");
                return Err(why);
            }
            None => return Ok(None),
        };
        let is_empty = path != "_count" && bucket["doc_count"] == 0;
        let value = value.filter(|value| value.is_finite() && !is_empty);
        return Ok(Some(value.unwrap_or(if zeros { 0.0 } else { f64::NAN })));
    }
    Ok(None)
}

/// The aggregation `name` of `at`, or the bucket `agg['key']` of it.
fn step<'a>(at: &'a Value, name: &str) -> Option<&'a Value> {
    if let Some(inner) = at.get(name) {
        return Some(inner);
    }
    let (agg, key) = name.strip_suffix("']")?.split_once("['")?;
    match &at.get(agg)?["buckets"] {
        Value::Object(buckets) => buckets.get(key),
        Value::Array(buckets) => buckets.iter().find(|bucket| {
            let is_key = |field: &str| match &bucket[field] {
                Value::String(text) => text == key,
                Value::Number(number) => number.to_string() == key,
                _ => false,
            };
            is_key("key") || is_key("key_as_string")
        }),
        _ => None,
    }
}

/// The value that `name` is in `at`; null when the aggregation has none.
fn last(at: &Value, name: &str) -> Option<Value> {
    match name {
        "_count" => return at.get("doc_count").cloned(),
        "_key" => return at.get("key").cloned(),
        "_bucket_count" => return counted(at),
        _ => {}
    }
    if let Some(metric) = at.get(name) {
        return metric.get("value").cloned();
    }
    let (metric, stat) = name
        .strip_suffix(']')
        .and_then(|name| name.split_once('['))
        .or_else(|| name.rsplit_once('.'))?;
    let metric = at.get(metric)?;
    if stat == "_bucket_count" {
        return counted(metric);
    }
    let bounds = &metric["std_deviation_bounds"];
    let bound = stat.strip_prefix("std_").and_then(|stat| bounds.get(stat));
    let value = metric.get(stat).or(bound);
    let value = value.or_else(|| metric.get("values")?.get(stat));
    // A name that the metric does not have is no gap.
    Some(value.cloned().unwrap_or(Value::Bool(false)))
}

/// How many buckets `agg` has.
fn counted(agg: &Value) -> Option<Value> {
    let count = match agg.get("buckets")? {
        Value::Array(buckets) => buckets.len(),
        Value::Object(buckets) => buckets.len(),
        _ => return None,
    };
    Some(Value::Number(Number::from(count)))
}

#[cfg(test)]
mod tests;
