//! The numbers `terms` and `multi_terms` order their buckets by: a metric of an aggregation inside.

use super::{
    digests, extended, nested,
    request::{Agg, AggKind, Metric, Sketch},
    state::State,
    tdigest::{self, Digest},
    values::to_f64,
};

/// The aggregation that `step`, the last of a path, names, and which of its values: `name`, `name.value` or
/// `name[value]`.
#[must_use]
pub fn parts(step: &str) -> (&str, Option<&str>) {
    if let Some((name, key)) = step.rsplit_once('[')
        && let Some(key) = key.strip_suffix(']')
    {
        return (name, Some(key));
    }
    match step.rsplit_once('.') {
        Some((name, key)) => (name, Some(key)),
        None => (step, None),
    }
}

/// The number at `path` in a bucket with the results `states` of `aggs`; `NaN` when it has none.
#[must_use]
pub fn value(aggs: &[Agg], states: &[State], path: &str) -> f64 {
    if let Some(value) = nested::value(aggs, states, path) {
        return value;
    }
    let (name, stat) = parts(path);
    let Some(at) = aggs.iter().position(|agg| agg.name == name) else {
        return f64::NAN;
    };
    let count = |n: u64| to_f64(i64::try_from(n).unwrap_or(i64::MAX));
    match (&aggs[at].kind, &states[at]) {
        (
            AggKind::Metric(metric),
            State::Stats {
                count: n,
                sum,
                min,
                max,
                squares,
            },
        ) => {
            let stat = match metric {
                Metric::Stats | Metric::ExtendedStats => stat.unwrap_or_default(),
                _ => super::render::metrics::stat(*metric),
            };
            let sigma = aggs[at].source.sigma;
            let own = squares.and_then(|squares| {
                extended::value(stat, count(*n), sum.value, squares.value, sigma)
            });
            let own = own.filter(|_| *n > 0 || stat == "sum_of_squares");
            own.unwrap_or_else(|| match stat {
                "count" => count(*n),
                "sum" => sum.value,
                // Without a value they are where a search for them starts, as in OpenSearch.
                "min" => *min,
                "max" => *max,
                "avg" if *n > 0 => sum.value / count(*n),
                _ => f64::NAN,
            })
        }
        (AggKind::Cardinality { .. }, State::Cardinality(distinct)) => count(distinct.count()),
        (AggKind::WeightedAvg(_), State::Weighted(weighted)) => weighted.mean(),
        (AggKind::MedianAbsoluteDeviation { compression }, State::Percentiles(digests)) => {
            digests::deviation(&mut digests.clone(), *compression)
        }
        (
            AggKind::Percentiles {
                is_ranks,
                sketch: Sketch::Digest(compression),
                ..
            },
            State::Percentiles(digests),
        ) => {
            let Some(of) = stat.and_then(|stat| stat.parse().ok()) else {
                return f64::NAN;
            };
            let mut merged = tdigest::reduce_twice(&mut digests.clone(), *compression);
            digests::shown(&mut merged, *is_ranks, of)
        }
        (AggKind::Percentiles { is_ranks, .. }, State::Hdr(histogram)) => {
            let of = stat.and_then(|stat| stat.parse().ok());
            of.map_or(f64::NAN, |of| digests::counted(histogram, *is_ranks, of))
        }
        _ => f64::NAN,
    }
}

/// Does to the digest that `path` reads what OpenSearch does when it orders a shard's buckets by it
/// ([`Digest::settle`]).
pub fn settle(aggs: &[Agg], states: &mut [State], path: &str) {
    let (step, rest) = path.split_once('>').unwrap_or((path, ""));
    let name = if rest.is_empty() { parts(step).0 } else { step };
    let Some(at) = aggs.iter().position(|agg| agg.name == name) else {
        return;
    };
    match &mut states[at] {
        State::Percentiles(digests) => digests.iter_mut().for_each(Digest::settle),
        State::Ranges(buckets) if !rest.is_empty() && aggs[at].kind.is_single() => {
            for bucket in buckets {
                settle(&aggs[at].subs, &mut bucket.subs, rest);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
