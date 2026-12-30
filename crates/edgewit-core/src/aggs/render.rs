//! Reduced aggregation states as OpenSearch's response shows them.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

use self::{fill::fill, ranges::range};
use super::{
    auto_dates::AutoDates,
    composite,
    histogram::{Frame, keys::Grid, limits::Span},
    measure, pipeline,
    plan::Plan,
    request::{Agg, AggKind, Order},
    scripted,
    state::{Bucket, State},
    values::{Key, Typed, to_f64, to_i64},
};
use crate::{
    breaker::{self, Charge},
    error::IndexError,
    search::column::Num,
    stop,
};

/// The `aggregations` object.
///
/// # Errors
///
/// `too_many_buckets_exception` when a histogram's empty buckets would pass `search.max_buckets`.
pub fn render(
    aggs: &[Agg],
    plans: &[Plan],
    mut states: Vec<State>,
    charge: &Charge,
) -> Result<Map<String, Value>, IndexError> {
    composite::page::cut(aggs, plans, &mut states);
    aggs.iter()
        .zip(plans)
        .zip(states)
        .filter(|((agg, _), _)| !matches!(agg.kind, AggKind::Pipeline(_)))
        .map(|((agg, plan), state)| Ok((agg.name.clone(), one(agg, plan, state, charge)?)))
        .collect()
}

fn one(agg: &Agg, plan: &Plan, mut state: State, charge: &Charge) -> Result<Value, IndexError> {
    if let Some(shown) = metrics::shown(agg, plan, &mut state) {
        // The bucket around counts the rest ([`breaker::bucket`]).
        breaker::grew(breaker::size_of(&shown) - breaker::shallow(&shown));
        return Ok(shown);
    }
    Ok(match (&agg.kind, state) {
        (
            AggKind::Range {
                ranges,
                keyed,
                dates,
            },
            State::Ranges(buckets),
        ) => range(agg, plan, ranges, buckets, *keyed, dates.as_ref(), charge)?,
        (AggKind::IpRange(ranges), State::Ranges(buckets)) => {
            let rows = ranges.shown().zip(buckets);
            ranges::listed(agg, plan, rows, ranges.keyed, charge)?
        }
        (AggKind::GeoDistance(rings), State::Ranges(buckets)) => {
            let rows = rings.shown().zip(buckets);
            ranges::listed(agg, plan, rows, rings.keyed, charge)?
        }
        (AggKind::Matrix(matrix), State::Matrix(seen)) => seen.shown(matrix)?,
        (AggKind::Scripted(_), State::Scripted(found)) => scripted::shown(plan, *found)?,
        (AggKind::Composite(_), State::Ranges(found)) => composite::page::noted(&found),
        (AggKind::Filters(filters), State::Ranges(found)) => {
            buckets::filters(agg, plan, filters, found, charge)?
        }
        (AggKind::Sampler(_), State::Ranges(found)) if is_unmapped(agg, plan, &found) => {
            json!({"doc_count": 0})
        }
        (kind, State::Ranges(mut found)) if kind.is_single() => match found.pop() {
            Some(one) => buckets::bucket(agg, plan, one, charge)?,
            None => Value::Null,
        },
        (AggKind::AutoDates(asked), State::Auto(found)) => {
            found::auto_dates(agg, plan, asked, *found, charge)?
        }
        (AggKind::Varied(asked), State::Varied(found)) => {
            found::varied(agg, plan, asked, *found, charge)?
        }
        (AggKind::Significant(asked), State::Significant(found)) => {
            significant::shown(agg, plan, asked, *found, charge)?
        }
        (_, State::Buckets(buckets)) => {
            let left_out = buckets.left_out;
            bucketed(agg, plan, (buckets.into_sorted(), left_out), charge)?
        }
        _ => Value::Null,
    })
}

/// Whether `found` is that of a `diversified_sampler` on a field that the index does not have.
fn is_unmapped(agg: &Agg, plan: &Plan, found: &[Bucket]) -> bool {
    let is_unknown = agg.source.field.is_some() && plan.typed == Typed::Unmapped;
    is_unknown && found.iter().all(|bucket| bucket.count == 0)
}

/// `terms`, `histogram`, `date_histogram`, and the others that find their buckets. `left_out` is how many documents are in
/// buckets that the only shard did not make.
fn bucketed(
    agg: &Agg,
    plan: &Plan,
    (buckets, left_out): (Vec<(Key, Bucket)>, u64),
    charge: &Charge,
) -> Result<Value, IndexError> {
    match &agg.kind {
        AggKind::Terms {
            size,
            min_doc_count,
            order,
            options,
        } => {
            let asked = (*size, *min_doc_count);
            let mut shown = terms(agg, plan, (buckets, left_out), asked, order, charge)?;
            if let (true, Some(Value::Array(buckets))) =
                (options.shows_error, shown.get_mut("buckets"))
            {
                for bucket in buckets.iter_mut().filter_map(Value::as_object_mut) {
                    bucket.insert("doc_count_error_upper_bound".into(), 0.into());
                }
            }
            Ok(shown)
        }
        AggKind::RareTerms(_) | AggKind::Grid(_) | AggKind::Adjacency(_) => {
            found::shown(agg, plan, buckets, charge)
        }
        AggKind::Histogram {
            interval,
            offset,
            frame,
        } => {
            let grid = Grid {
                interval: *interval,
                offset: *offset,
            };
            // Half an interval more, so that no rounding keeps the key where it is.
            let next = |key: &Key| Key::Double(grid.round(as_f64(key) + interval + interval / 2.0));
            let bounds = plan.extended.map(|bound| grid.round(bound));
            histogram(agg, plan, buckets, frame, (bounds, next), charge)
        }
        AggKind::DateHistogram { frame, .. } => {
            let Some(rounding) = agg.kind.rounding() else {
                return Ok(Value::Null);
            };
            let next = |key: &Key| Key::Long(rounding.next(to_i64(as_f64(key))));
            let bounds = plan
                .extended
                .map(|bound| to_f64(rounding.shifted(to_i64(bound))));
            histogram(agg, plan, buckets, frame, (bounds, next), charge)
        }
        _ => Ok(Value::Null),
    }
}

/// The buckets of a histogram, with the empty ones between and up to `bounds`; `next` gives the key after one.
fn histogram(
    agg: &Agg,
    plan: &Plan,
    mut buckets: Vec<(Key, Bucket)>,
    frame: &Frame,
    (bounds, next): (Span, impl Fn(&Key) -> Key),
    charge: &Charge,
) -> Result<Value, IndexError> {
    if frame.min_doc_count == 0 {
        fill(agg, &mut buckets, bounds, next)?;
    }
    buckets.retain(|(_, bucket)| bucket.count >= frame.min_doc_count);
    if !frame.order.is_empty() {
        buckets = first(agg, &frame.order, buckets, usize::MAX);
    }
    let entries = buckets.into_iter().map(|(key, bucket)| {
        let (shown, text) = shown_key(&agg.kind, plan, &key);
        (shown, text, bucket)
    });
    listed(agg, plan, entries, frame.keyed, charge)
}

pub(super) fn number(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// The `value` of a metric: a number, or Java's text where JSON has none (`"NaN"`, `"Infinity"`).
pub(super) fn measured(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or_else(|| java_double(value).into(), Value::Number)
}

fn terms(
    agg: &Agg,
    plan: &Plan,
    (mut buckets, left_out): (Vec<(Key, Bucket)>, u64),
    (size, min_doc_count): (usize, u64),
    order: &[Order],
    charge: &Charge,
) -> Result<Value, IndexError> {
    buckets.retain(|(_, bucket)| bucket.count >= min_doc_count);
    let count = |buckets: &[(Key, Bucket)]| buckets.iter().map(|(_, one)| one.count).sum::<u64>();
    let all = count(&buckets);
    let buckets = first(agg, order, buckets, size);
    let other = left_out + all - count(&buckets);
    let entries = buckets.into_iter().map(|(key, bucket)| {
        let (shown, text) = shown_key(&agg.kind, plan, &key);
        (shown, text, bucket)
    });
    let Value::Object(mut out) = listed(agg, plan, entries, false, charge)? else {
        return Ok(Value::Null);
    };
    out.insert("doc_count_error_upper_bound".into(), 0.into());
    out.insert("sum_other_doc_count".into(), other.into());
    Ok(Value::Object(out))
}

/// The `key` and `key_as_string` of a bucket.
pub(crate) fn shown_key(kind: &AggKind, plan: &Plan, key: &Key) -> (Value, Option<String>) {
    if matches!(key, Key::Nothing) {
        return (Value::Null, None);
    }
    let text = match (kind, key) {
        (AggKind::DateHistogram { zone, .. } | AggKind::AutoDates(AutoDates { zone, .. }), _) => {
            plan.typed.text_in(as_f64(key), zone)
        }
        (AggKind::Histogram { .. }, _) => plan.text(as_f64(key)),
        (AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_), _) => {
            plan.text_of_key(key, matches!(kind, AggKind::RareTerms(_)))
        }
        _ => None,
    };
    let shown = match kind {
        AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_) => {
            plan.typed.key_value(key)
        }
        AggKind::Grid(cells) => match key {
            Key::Long(cell) => Some(cells.grid.name(*cell).into()),
            _ => None,
        },
        _ => None,
    };
    (shown.unwrap_or_else(|| key_value(key)), text)
}

/// The first `size` of `buckets` in OpenSearch's order, with the key ascending to break ties; a metric without a value
/// sorts last.
fn first(
    agg: &Agg,
    order: &[Order],
    mut buckets: Vec<(Key, Bucket)>,
    size: usize,
) -> Vec<(Key, Bucket)> {
    let paths: Vec<&String> = order
        .iter()
        .filter_map(|entry| match entry {
            Order::Metric { path, .. } => Some(path),
            _ => None,
        })
        .collect();
    let mut rows: Vec<(Vec<f64>, (Key, Bucket))> = Vec::with_capacity(buckets.len());
    for mut bucket in buckets.drain(..) {
        let states = &mut bucket.1.subs;
        let values = paths.iter().map(|path| {
            measure::settle(&agg.subs, states, path);
            measure::value(&agg.subs, states, path)
        });
        rows.push((values.collect(), bucket));
    }
    if size < rows.len() {
        // Few of many are shown: the others need no order among themselves.
        rows.select_nth_unstable_by(size, |a, b| compare(order, a, b));
        rows.truncate(size);
    }
    rows.sort_by(|a, b| compare(order, a, b));
    rows.into_iter().map(|(_, bucket)| bucket).collect()
}

fn compare(
    order: &[Order],
    (x, a): &(Vec<f64>, (Key, Bucket)),
    (y, b): &(Vec<f64>, (Key, Bucket)),
) -> Ordering {
    let mut values = x.iter().zip(y);
    for entry in order {
        let ordering = match entry {
            Order::Key { ascending } => directed(a.0.cmp(&b.0), *ascending),
            Order::Count { ascending } => directed(a.1.count.cmp(&b.1.count), *ascending),
            Order::Metric { ascending, .. } => match values.next() {
                Some((x, y)) if x.is_nan() || y.is_nan() => x.is_nan().cmp(&y.is_nan()),
                Some((x, y)) => directed(x.total_cmp(y), *ascending),
                None => Ordering::Equal,
            },
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    a.0.cmp(&b.0)
}

pub(super) fn directed(ordering: Ordering, ascending: bool) -> Ordering {
    if ascending {
        ordering
    } else {
        ordering.reverse()
    }
}

/// Buckets as a list or, when `keyed`, an object by key text.
fn listed(
    agg: &Agg,
    plan: &Plan,
    entries: impl Iterator<Item = (Value, Option<String>, Bucket)>,
    keyed: bool,
    charge: &Charge,
) -> Result<Value, IndexError> {
    let mut list = Vec::new();
    let mut by_key = Map::new();
    let has_pipelines = pipeline::has(&agg.subs);
    for (key, text, bucket) in entries {
        if stop::shown() {
            break;
        }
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
        out.extend(render(&agg.subs, &plan.subs, bucket.subs, charge)?);
        let mut shown = Value::Object(out);
        breaker::grew(shown.as_object().map_or(0, breaker::bucket));
        charge.check(&agg.name)?;
        if keyed {
            if has_pipelines {
                shown[pipeline::PLACE] = by_key.len().into();
            }
            by_key.insert(name, shown);
        } else {
            list.push(shown);
        }
    }
    Ok(if keyed {
        json!({"buckets": by_key})
    } else {
        json!({"buckets": list})
    })
}

fn as_f64(key: &Key) -> f64 {
    key.number().map_or(f64::NAN, Num::as_f64)
}

fn key_value(key: &Key) -> Value {
    match key {
        Key::Long(n) => Value::from(*n),
        Key::Big(n) => Value::from(*n),
        Key::Double(x) => number(*x),
        Key::Text(text) => Value::String(text.to_string()),
        Key::Nothing => Value::Null,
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

mod buckets;
pub mod fill;
mod found;
pub(super) mod metrics;
mod ranges;
mod significant;

#[cfg(test)]
mod tests;
