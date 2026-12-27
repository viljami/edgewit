//! The numbers of the metric aggregations as OpenSearch's response shows them.

use serde_json::{Map, Value, json};

use super::{java_double, measured, number};
use crate::aggs::{
    digests,
    distinct::SKETCH,
    extended,
    plan::Plan,
    request::{Agg, AggKind, Metric, Sketch},
    state::State,
    tdigest,
    values::{Typed, to_f64},
};

/// The stat a single-value metric shows.
#[must_use]
pub fn stat(metric: Metric) -> &'static str {
    match metric {
        Metric::Avg => "avg",
        Metric::Min => "min",
        Metric::Max => "max",
        Metric::Sum => "sum",
        Metric::Stats | Metric::ExtendedStats | Metric::ValueCount => "count",
    }
}

/// The result of a metric aggregation, `None` when `agg` is another.
pub fn shown(agg: &Agg, plan: &Plan, state: &mut State) -> Option<Value> {
    Some(match (&agg.kind, state) {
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
            let mut out = stats(*metric, plan, *count, sum.value, *min, *max);
            if let Some(squares) = squares {
                let text = |stat: &str, value| text(plan, value, !stat.starts_with("std_"));
                let of = (*count, sum.value, squares.value);
                extended::fields(&mut out, of, agg.source.sigma, &text);
            }
            Value::Object(out)
        }
        (
            AggKind::Percentiles {
                of,
                is_ranks,
                keyed,
                sketch: Sketch::Digest(compression),
            },
            State::Percentiles(shards),
        ) => {
            let mut merged = tdigest::reduce_twice(shards, *compression);
            let values = of.iter();
            let values = values.map(|of| (*of, digests::shown(&mut merged, *is_ranks, *of)));
            percentiles(&values.collect::<Vec<_>>(), *keyed, plan)
        }
        (
            AggKind::Percentiles {
                of,
                is_ranks,
                keyed,
                ..
            },
            State::Hdr(histogram),
        ) => {
            let values = of.iter();
            let values = values.map(|of| (*of, digests::counted(histogram, *is_ranks, *of)));
            percentiles(&values.collect::<Vec<_>>(), *keyed, plan)
        }
        (AggKind::MedianAbsoluteDeviation { compression }, State::Percentiles(shards)) => {
            let value = digests::deviation(shards, *compression);
            Value::Object(single(plan, value, !value.is_nan()))
        }
        (AggKind::Cardinality { .. }, State::Cardinality(distinct))
            if agg.name.starts_with(SKETCH) =>
        {
            json!({"value": distinct.text()})
        }
        (AggKind::Cardinality { .. }, State::Cardinality(distinct)) => {
            json!({"value": distinct.count()})
        }
        (AggKind::WeightedAvg(_), State::Weighted(weighted)) => {
            weighted.shown(plan.decimal.as_ref())
        }
        (AggKind::GeoBounds { wraps }, State::Points(points)) => points.shown_bounds(*wraps),
        (AggKind::GeoCentroid, State::Points(points)) => points.shown_centroid(),
        _ => return None,
    })
}

/// A value as text, as the aggregation's or the field's format shows it. The stats of a boolean show it as a JSON boolean,
/// and those of an `unsigned_long` as a number.
pub(super) fn text(plan: &Plan, value: f64, is_json: bool) -> Option<Value> {
    match plan.typed {
        Typed::Bool if is_json => return Some(Value::Bool(value != 0.0)),
        Typed::Unsigned if is_json && plan.decimal.is_none() => return Some(measured(value)),
        _ => {}
    }
    plan.text(value).map(Value::String)
}

/// The one number `value`, as text too when it `has_text`.
fn single(plan: &Plan, value: f64, has_text: bool) -> Map<String, Value> {
    let mut out = Map::new();
    let shown = if has_text { measured } else { number };
    out.insert("value".into(), shown(value));
    if has_text && let Some(text) = text(plan, value, false) {
        out.insert("value_as_string".into(), text);
    }
    out
}

fn stats(
    metric: Metric,
    plan: &Plan,
    count: u64,
    sum: f64,
    min: f64,
    max: f64,
) -> Map<String, Value> {
    let n = to_f64(i64::try_from(count).unwrap_or(i64::MAX));
    let avg = if count == 0 { f64::NAN } else { sum / n };
    let mut out = Map::new();
    match metric {
        Metric::Avg => return single(plan, avg, count > 0),
        Metric::Min => return single(plan, min, min.is_finite()),
        Metric::Max => return single(plan, max, max.is_finite()),
        Metric::Sum => return single(plan, sum, true),
        Metric::ValueCount => {
            out.insert("value".into(), count.into());
        }
        Metric::Stats | Metric::ExtendedStats => {
            let (min, max) = if count == 0 {
                (f64::NAN, f64::NAN)
            } else {
                (min, max)
            };
            out.insert("count".into(), count.into());
            for (name, value) in [("min", min), ("max", max), ("avg", avg), ("sum", sum)] {
                let shown = if count > 0 { measured } else { number };
                out.insert(name.into(), shown(value));
                if count > 0
                    && let Some(text) = text(plan, value, true)
                {
                    out.insert(format!("{name}_as_string"), text);
                }
            }
        }
    }
    out
}

fn percentiles(values: &[(f64, f64)], keyed: bool, plan: &Plan) -> Value {
    let text = |value: f64| (!value.is_nan()).then(|| plan.text(value)).flatten();
    if keyed {
        let mut out = Map::new();
        for (of, value) in values {
            let key = java_double(*of);
            out.insert(key.clone(), number(*value));
            if let Some(text) = text(*value) {
                out.insert(format!("{key}_as_string"), text.into());
            }
        }
        return json!({"values": out});
    }
    let list = values.iter().map(|(of, value)| {
        let mut out = Map::new();
        out.insert("key".into(), number(*of));
        out.insert("value".into(), number(*value));
        if let Some(text) = text(*value) {
            out.insert("value_as_string".into(), text.into());
        }
        Value::Object(out)
    });
    json!({"values": list.collect::<Vec<_>>()})
}
