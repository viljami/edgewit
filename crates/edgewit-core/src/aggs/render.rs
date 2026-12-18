//! Reduced aggregation states as OpenSearch's response shows them.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

use super::{
    calendar,
    plan::Plan,
    request::{Agg, AggKind, Metric, Order},
    state::{Bucket, State, metric_value},
    tdigest,
    values::{Key, Typed, to_f64, to_i64},
};

/// The `aggregations` object.
#[must_use]
pub fn render(aggs: &[Agg], plans: &[Plan], states: Vec<State>) -> Map<String, Value> {
    aggs.iter()
        .zip(plans)
        .zip(states)
        .filter(|((agg, _), _)| !matches!(agg.kind, AggKind::Pipeline(_)))
        .map(|((agg, plan), state)| (agg.name.clone(), one(agg, plan, state)))
        .collect()
}

/// The stat a single-value metric shows.
#[must_use]
pub fn metric_stat(metric: Metric) -> &'static str {
    match metric {
        Metric::Avg => "avg",
        Metric::Min => "min",
        Metric::Max => "max",
        Metric::Sum => "sum",
        Metric::Stats | Metric::ExtendedStats | Metric::ValueCount => "count",
    }
}

fn one(agg: &Agg, plan: &Plan, state: State) -> Value {
    match (&agg.kind, state) {
        (
            AggKind::Metric(metric),
            State::Stats {
                count,
                sum,
                min,
                max,
                squares,
            },
        ) => {
            let mut out = stats(*metric, &plan.typed, count, sum.value, min, max);
            if let (Some(squares), Value::Object(object)) = (squares, &mut out) {
                super::extended::fields(object, count, sum.value, squares.value, agg.source.sigma);
            }
            out
        }
        (AggKind::Percentiles { percents, keyed }, State::Percentiles(mut digests)) => {
            let mut merged = tdigest::reduce(&mut digests);
            let empty = merged.size() == 0.0;
            let values: Vec<(f64, f64)> = percents
                .iter()
                .map(|p| {
                    (
                        *p,
                        if empty {
                            f64::NAN
                        } else {
                            merged.quantile(p / 100.0)
                        },
                    )
                })
                .collect();
            percentiles(&values, *keyed, &plan.typed)
        }
        (AggKind::Cardinality { .. }, State::Cardinality(distinct)) => {
            json!({"value": distinct.count()})
        }
        (AggKind::Range { ranges, keyed }, State::Ranges(buckets)) => {
            range(agg, plan, ranges, buckets, *keyed)
        }
        (_, State::Buckets(buckets)) => bucketed(agg, plan, buckets.into_sorted()),
        _ => Value::Null,
    }
}

/// `terms`, `histogram` and `date_histogram`.
fn bucketed(agg: &Agg, plan: &Plan, mut buckets: Vec<(Key, Bucket)>) -> Value {
    match &agg.kind {
        AggKind::Terms {
            size,
            min_doc_count,
            order,
        } => terms(agg, plan, buckets, *size, *min_doc_count, order),
        AggKind::Histogram {
            interval,
            offset,
            min_doc_count,
            keyed,
            ..
        } => {
            if *min_doc_count == 0 {
                let round = |x: f64| ((x - offset) / interval).floor() * interval + offset;
                let bounds = plan.bounds.map(|(lo, hi)| (lo.map(round), hi.map(round)));
                fill(agg, &mut buckets, bounds, |key| {
                    Key::Double(round(as_f64(key) + interval))
                });
            }
            let shown = buckets
                .into_iter()
                .filter(|(_, b)| b.count >= *min_doc_count);
            listed(
                agg,
                plan,
                shown.map(|(key, bucket)| (key_value(&key), None, bucket)),
                *keyed,
            )
        }
        AggKind::DateHistogram {
            interval: Some(interval),
            zone,
            min_doc_count,
            keyed,
            ..
        } => {
            if *min_doc_count == 0 {
                let round = |x: f64| to_f64(calendar::round_in(*interval, *zone, to_i64(x)));
                let bounds = plan.bounds.map(|(lo, hi)| (lo.map(round), hi.map(round)));
                fill(agg, &mut buckets, bounds, |key| {
                    Key::Long(calendar::next_in(*interval, *zone, to_i64(as_f64(key))))
                });
            }
            let shown = buckets
                .into_iter()
                .filter(|(_, b)| b.count >= *min_doc_count);
            let entries = shown.map(|(key, bucket)| {
                let text = plan.typed.text_in(as_f64(&key), *zone);
                (key_value(&key), text, bucket)
            });
            listed(agg, plan, entries, *keyed)
        }
        _ => Value::Null,
    }
}

pub(super) fn number(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// A value as text, as the field's format shows it; a boolean's stats show it as a JSON boolean.
fn as_text(typed: &Typed, value: f64, json_bool: bool) -> Option<Value> {
    if json_bool && *typed == Typed::Bool {
        return Some(Value::Bool(value != 0.0));
    }
    typed.text(value).map(Value::String)
}

fn stats(metric: Metric, typed: &Typed, count: u64, sum: f64, min: f64, max: f64) -> Value {
    let n = to_f64(i64::try_from(count).unwrap_or(i64::MAX));
    let avg = if count == 0 { f64::NAN } else { sum / n };
    let single = |value: f64, shown: bool| {
        let mut out = Map::new();
        out.insert("value".into(), number(value));
        if shown && let Some(text) = as_text(typed, value, false) {
            out.insert("value_as_string".into(), text);
        }
        Value::Object(out)
    };
    match metric {
        Metric::Avg => single(avg, count > 0),
        Metric::Min => single(min, min.is_finite()),
        Metric::Max => single(max, max.is_finite()),
        Metric::Sum => single(sum, true),
        Metric::ValueCount => json!({"value": count}),
        Metric::Stats | Metric::ExtendedStats => {
            let (min, max) = if count == 0 {
                (f64::NAN, f64::NAN)
            } else {
                (min, max)
            };
            let mut out = Map::new();
            out.insert("count".into(), count.into());
            for (name, value) in [("min", min), ("max", max), ("avg", avg), ("sum", sum)] {
                out.insert(name.into(), number(value));
                if count > 0
                    && let Some(text) = as_text(typed, value, true)
                {
                    out.insert(format!("{name}_as_string"), text);
                }
            }
            Value::Object(out)
        }
    }
}

fn percentiles(values: &[(f64, f64)], keyed: bool, typed: &Typed) -> Value {
    let text = |value: f64| {
        if value.is_nan() {
            None
        } else {
            typed.text(value)
        }
    };
    if keyed {
        let mut out = Map::new();
        for (percent, value) in values {
            let key = java_double(*percent);
            out.insert(key.clone(), number(*value));
            if let Some(text) = text(*value) {
                out.insert(format!("{key}_as_string"), text.into());
            }
        }
        json!({"values": out})
    } else {
        let list: Vec<Value> = values
            .iter()
            .map(|(percent, value)| {
                let mut out = Map::new();
                out.insert("key".into(), number(*percent));
                out.insert("value".into(), number(*value));
                if let Some(text) = text(*value) {
                    out.insert("value_as_string".into(), text.into());
                }
                Value::Object(out)
            })
            .collect();
        json!({"values": list})
    }
}

fn terms(
    agg: &Agg,
    plan: &Plan,
    mut buckets: Vec<(Key, Bucket)>,
    size: usize,
    min_doc_count: u64,
    order: &[Order],
) -> Value {
    buckets.retain(|(_, bucket)| bucket.count >= min_doc_count);
    buckets.sort_by(|a, b| compare(agg, order, a, b));
    let other: u64 = buckets
        .iter()
        .skip(size)
        .map(|(_, bucket)| bucket.count)
        .sum();
    buckets.truncate(size);
    let entries = buckets.into_iter().map(|(key, bucket)| {
        let text = match key {
            Key::Text(_) => None,
            _ => plan.typed.text(as_f64(&key)),
        };
        (key_value(&key), text, bucket)
    });
    let Value::Object(mut out) = listed(agg, plan, entries, false) else {
        return Value::Null;
    };
    out.insert("doc_count_error_upper_bound".into(), 0.into());
    out.insert("sum_other_doc_count".into(), other.into());
    Value::Object(out)
}

/// OpenSearch's bucket order, with the key ascending to break ties; a metric without a value sorts last.
fn compare(agg: &Agg, order: &[Order], a: &(Key, Bucket), b: &(Key, Bucket)) -> Ordering {
    for entry in order {
        let ordering = match entry {
            Order::Key { ascending } => directed(a.0.cmp(&b.0), *ascending),
            Order::Count { ascending } => directed(a.1.count.cmp(&b.1.count), *ascending),
            Order::Metric { path, ascending } => {
                let x = metric_value(&agg.subs, &a.1.subs, path);
                let y = metric_value(&agg.subs, &b.1.subs, path);
                match (x.is_nan(), y.is_nan()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    _ => directed(x.total_cmp(&y), *ascending),
                }
            }
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    a.0.cmp(&b.0)
}

fn directed(ordering: Ordering, ascending: bool) -> Ordering {
    if ascending {
        ordering
    } else {
        ordering.reverse()
    }
}

/// Adds the empty buckets between the first and last keys, widened to `bounds`.
fn fill(
    agg: &Agg,
    buckets: &mut Vec<(Key, Bucket)>,
    bounds: Option<(Option<f64>, Option<f64>)>,
    next: impl Fn(&Key) -> Key,
) {
    let (low, high) = bounds.unwrap_or((None, None));
    let first = buckets.first().map(|(key, _)| as_f64(key));
    let last = buckets.last().map(|(key, _)| as_f64(key));
    let Some(start) = [first, low].into_iter().flatten().reduce(f64::min) else {
        return;
    };
    let Some(end) = [last, high].into_iter().flatten().reduce(f64::max) else {
        return;
    };
    let template = |key: f64| {
        if matches!(agg.kind, AggKind::DateHistogram { .. }) {
            Key::Long(to_i64(key))
        } else {
            Key::Double(key)
        }
    };
    let mut filled: Vec<(Key, Bucket)> = Vec::new();
    let mut existing = std::mem::take(buckets).into_iter().peekable();
    let mut key = template(start);
    while as_f64(&key) <= end {
        match existing.peek() {
            Some((next_key, _)) if *next_key == key => {
                if let Some(entry) = existing.next() {
                    filled.push(entry);
                }
            }
            _ => filled.push((key.clone(), super::state::empty(&agg.subs))),
        }
        key = next(&key);
    }
    filled.extend(existing);
    *buckets = filled;
}

/// Buckets as a list or, when `keyed`, an object by key text.
fn listed(
    agg: &Agg,
    plan: &Plan,
    entries: impl Iterator<Item = (Value, Option<String>, Bucket)>,
    keyed: bool,
) -> Value {
    let entries: Vec<_> = entries.collect();
    let piped = if agg
        .subs
        .iter()
        .any(|sub| matches!(sub.kind, AggKind::Pipeline(_)))
    {
        let buckets: Vec<&Bucket> = entries.iter().map(|(_, _, bucket)| bucket).collect();
        let keys: Vec<f64> = entries
            .iter()
            .map(|(key, _, _)| key.as_f64().unwrap_or(f64::NAN))
            .collect();
        super::pipeline::compute(&agg.subs, &buckets, &keys)
    } else {
        vec![Vec::new(); entries.len()]
    };
    let mut list = Vec::new();
    let mut by_key = Map::new();
    for ((key, text, bucket), piped) in entries.into_iter().zip(piped) {
        let mut out = Map::new();
        let name = text.clone().unwrap_or_else(|| match &key {
            Value::String(text) => text.clone(),
            Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), java_double),
            other => other.to_string(),
        });
        out.insert("key".into(), key);
        if let Some(text) = text {
            out.insert("key_as_string".into(), text.into());
        }
        out.insert("doc_count".into(), bucket.count.into());
        out.extend(render(&agg.subs, &plan.subs, bucket.subs));
        out.extend(piped);
        if keyed {
            by_key.insert(name, Value::Object(out));
        } else {
            list.push(Value::Object(out));
        }
    }
    if keyed {
        json!({"buckets": by_key})
    } else {
        json!({"buckets": list})
    }
}

/// A `range` bucket with its bounds and its own key, if the request named one.
type RangeEntry = (Option<f64>, Option<f64>, Option<String>, Bucket);

fn range(
    agg: &Agg,
    plan: &Plan,
    specs: &[super::request::RangeSpec],
    buckets: Vec<Bucket>,
    keyed: bool,
) -> Value {
    let mut entries: Vec<RangeEntry> = plan
        .ranges
        .iter()
        .zip(specs)
        .zip(buckets)
        .map(|(((from, to), spec), bucket)| (*from, *to, spec.key.clone(), bucket))
        .collect();
    let bound = |x: Option<f64>, none: f64| x.unwrap_or(none);
    entries.sort_by(|a, b| {
        bound(a.0, f64::NEG_INFINITY)
            .total_cmp(&bound(b.0, f64::NEG_INFINITY))
            .then(bound(a.1, f64::INFINITY).total_cmp(&bound(b.1, f64::INFINITY)))
    });
    let mut list = Vec::new();
    let mut by_key = Map::new();
    for (from, to, key, bucket) in entries {
        let text = |x: Option<f64>| x.map(|x| plan.typed.text(x).unwrap_or_else(|| java_double(x)));
        let key = key.unwrap_or_else(|| {
            format!(
                "{}-{}",
                text(from).unwrap_or_else(|| "*".into()),
                text(to).unwrap_or_else(|| "*".into())
            )
        });
        let mut out = Map::new();
        if !keyed {
            out.insert("key".into(), key.clone().into());
        }
        for (name, x) in [("from", from), ("to", to)] {
            if let Some(x) = x {
                out.insert(name.into(), number(x));
                if let Some(text) = plan.typed.text(x) {
                    out.insert(format!("{name}_as_string"), text.into());
                }
            }
        }
        out.insert("doc_count".into(), bucket.count.into());
        out.extend(render(&agg.subs, &plan.subs, bucket.subs));
        if keyed {
            by_key.insert(key, Value::Object(out));
        } else {
            list.push(Value::Object(out));
        }
    }
    if keyed {
        json!({"buckets": by_key})
    } else {
        json!({"buckets": list})
    }
}

fn as_f64(key: &Key) -> f64 {
    match key {
        Key::Long(n) => to_f64(*n),
        Key::Double(x) => *x,
        Key::Text(_) => f64::NAN,
    }
}

fn key_value(key: &Key) -> Value {
    match key {
        Key::Long(n) => Value::from(*n),
        Key::Double(x) => number(*x),
        Key::Text(text) => Value::String(text.clone()),
    }
}

/// A double as Java's `Double.toString` writes it: `2.0`, `0.1`, `1.0E7`.
#[must_use]
pub fn java_double(value: f64) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "NaN".into()
        } else if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let magnitude = value.abs();
    if magnitude == 0.0 || (1e-3..1e7).contains(&magnitude) {
        let text = value.to_string();
        return if text.contains('.') {
            text
        } else {
            format!("{text}.0")
        };
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let mantissa = if mantissa.contains('.') {
        mantissa.to_owned()
    } else {
        format!("{mantissa}.0")
    };
    format!("{mantissa}E{exponent}")
}

#[cfg(test)]
mod tests;
