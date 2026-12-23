//! Sibling pipelines: one result over the buckets of an aggregation beside them, as OpenSearch's
//! `BucketMetricsPipelineAggregator` and its kinds compute it.

use serde_json::{Map, Value, json};

use super::{Pipeline, Sibling, buckets::keyed, path::Path};
use crate::{
    aggs::{
        composite, extended,
        render::{java_double, number},
        request::Agg,
        values::to_f64,
    },
    error::IndexError,
};

/// The result of `sibling` over the buckets its path leads to in `rendered`, the results of `aggs`.
pub(super) fn show(
    sibling: &Sibling,
    pipeline: &Pipeline,
    aggs: &[Agg],
    rendered: &Map<String, Value>,
) -> Result<Map<String, Value>, IndexError> {
    let path = pipeline.paths.first().map_or("", |(_, path)| path.as_str());
    let (name, path) = Path::read(path)?.split();
    let mut values = Vec::new();
    let found = aggs
        .iter()
        .find(|agg| agg.name == name)
        .zip(rendered.get(&name));
    if let Some((agg, result)) = found {
        let subs = composite::subs_of(aggs, agg);
        for (key, bucket) in keyed(result) {
            if let Some(value) = path.value((agg, subs), bucket, pipeline.insert_zeros)?
                && !value.is_nan()
            {
                values.push((key, value));
            }
        }
    }
    Ok(match sibling {
        Sibling::Min => extreme(pipeline, values, |value, best| value < best),
        Sibling::Max => extreme(pipeline, values, |value, best| value > best),
        Sibling::Avg => {
            let count = values.len();
            pipeline.single(sum(&values) / float(count))
        }
        Sibling::Sum => pipeline.single(sum(&values)),
        Sibling::Stats => stats(pipeline, &values),
        Sibling::ExtendedStats { sigma } => extended_stats(pipeline, &values, *sigma),
        Sibling::Percentiles { percents, keyed } => percentiles(pipeline, values, percents, *keyed),
    })
}

fn float(count: usize) -> f64 {
    to_f64(i64::try_from(count).unwrap_or(i64::MAX))
}

fn sum(values: &[(String, f64)]) -> f64 {
    values.iter().fold(0.0, |sum, (_, value)| sum + value)
}

/// `min_bucket` and `max_bucket`: the value that `beats` the others, and the keys of the buckets that have it.
fn extreme(
    pipeline: &Pipeline,
    values: Vec<(String, f64)>,
    beats: fn(f64, f64) -> bool,
) -> Map<String, Value> {
    let mut best = f64::NAN;
    let mut keys = Vec::new();
    for (key, value) in values {
        if keys.is_empty() || beats(value, best) {
            best = value;
            keys = vec![key];
        } else if !beats(best, value) {
            keys.push(key);
        }
    }
    let mut shown = pipeline.single(best);
    shown.insert("keys".into(), json!(keys));
    shown
}

fn stats(pipeline: &Pipeline, values: &[(String, f64)]) -> Map<String, Value> {
    let numbers = || values.iter().map(|(_, value)| *value);
    let sum = sum(values);
    let mut shown = Map::new();
    shown.insert("count".into(), values.len().into());
    for (name, value) in [
        ("min", numbers().reduce(f64::min).unwrap_or(f64::NAN)),
        ("max", numbers().reduce(f64::max).unwrap_or(f64::NAN)),
        ("avg", sum / float(values.len())),
        ("sum", sum),
    ] {
        shown.insert(name.into(), number(value));
        text(pipeline, &mut shown, name, value, !values.is_empty());
    }
    shown
}

/// Adds `value` as text under `name`, when the pipeline has a `format` and there are values to show.
fn text(
    pipeline: &Pipeline,
    shown: &mut Map<String, Value>,
    name: &str,
    value: f64,
    has_values: bool,
) {
    if let (Some(format), true) = (&pipeline.format, has_values) {
        shown.insert(format!("{name}_as_string"), format.show(value).into());
    }
}

fn extended_stats(pipeline: &Pipeline, values: &[(String, f64)], sigma: f64) -> Map<String, Value> {
    let count = u64::try_from(values.len()).unwrap_or(u64::MAX);
    let sum = sum(values);
    let squares = values
        .iter()
        .fold(0.0, |sum, (_, value)| sum + value * value);
    let mut shown = stats(pipeline, values);
    let mut added = Map::new();
    extended::fields(&mut added, count, sum, squares, Some(sigma));
    for (name, value) in added {
        let bounds = value.as_object().map(|bounds| {
            let mut texts = Map::new();
            for (name, value) in bounds {
                let value = value.as_f64().unwrap_or(f64::NAN);
                text(pipeline, &mut texts, name, value, count > 0);
            }
            texts
        });
        if let Some(texts) = bounds {
            shown.insert(name.clone(), value);
            if !texts.is_empty() {
                let plain = texts
                    .into_iter()
                    .map(|(name, text)| (name.replace("_as_string", ""), text));
                shown.insert(format!("{name}_as_string"), Value::Object(plain.collect()));
            }
        } else {
            let number = value.as_f64().unwrap_or(f64::NAN);
            shown.insert(name.clone(), value);
            text(pipeline, &mut shown, &name, number, count > 0);
        }
    }
    shown
}

/// `percentiles_bucket`: the value nearest to each percent, never one between two.
fn percentiles(
    pipeline: &Pipeline,
    values: Vec<(String, f64)>,
    percents: &[f64],
    is_keyed: bool,
) -> Map<String, Value> {
    let mut sorted: Vec<f64> = values.into_iter().map(|(_, value)| value).collect();
    sorted.sort_by(f64::total_cmp);
    let last = float(sorted.len().saturating_sub(1));
    let at = |percent: f64| {
        let place = crate::aggs::values::to_i64(percent / 100.0 * last + 0.5);
        let place = usize::try_from(place).unwrap_or(0);
        sorted.get(place).copied().unwrap_or(f64::NAN)
    };
    let shown: Value = if is_keyed {
        let mut shown = Map::new();
        for percent in percents {
            pipeline.add(&mut shown, &java_double(*percent), at(*percent));
        }
        shown.into()
    } else {
        let entries = percents.iter().map(|percent| {
            let mut entry = Map::new();
            let value = at(*percent);
            entry.insert("key".into(), number(*percent));
            pipeline.add(&mut entry, &java_double(*percent), value);
            entry.remove(&java_double(*percent));
            entry.insert("value".into(), number(value));
            Value::Object(entry)
        });
        entries.collect::<Vec<_>>().into()
    };
    let mut out = Map::new();
    out.insert("values".into(), shown);
    out
}
