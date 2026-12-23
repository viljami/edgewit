//! OpenSearch's `MovingFunctions`, which `moving_avg` models and `moving_fn` scripts run over a window of bucket
//! values. Each skips `NaN` values, and gives `NaN` when nothing is left, as OpenSearch does.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/moving-function/>

use super::values::to_f64;

/// The function `name` over `values`, with `arg` its second argument (`alpha` for `ewma`, the average for `stdDev`).
#[must_use]
pub fn call(name: &str, values: &[f64], arg: f64) -> f64 {
    let finite = || values.iter().copied().filter(|value| !value.is_nan());
    match name {
        "max" => values.iter().copied().reduce(f64::max).unwrap_or(f64::NAN),
        "min" => values.iter().copied().reduce(f64::min).unwrap_or(f64::NAN),
        // `sum()` of nothing is `-0.0`.
        "sum" => finite().fold(0.0, |sum, value| sum + value),
        "unweightedAvg" => unweighted_avg(values),
        "linearWeightedAvg" => linear_weighted_avg(values),
        "stdDev" => {
            if arg.is_nan() {
                return f64::NAN;
            }
            let (squares, count) = finite().fold((0.0, 0_i64), |(squares, count), value| {
                (squares + (value - arg).powi(2), count + 1)
            });
            (squares / to_f64(count)).sqrt()
        }
        "ewma" => ewma(values, arg),
        _ => f64::NAN,
    }
}

/// The plain average.
#[must_use]
pub fn unweighted_avg(values: &[f64]) -> f64 {
    let (sum, count) = values
        .iter()
        .filter(|value| !value.is_nan())
        .fold((0.0, 0_i64), |(sum, count), value| (sum + value, count + 1));
    if count == 0 {
        f64::NAN
    } else {
        sum / to_f64(count)
    }
}

/// The average weighted 1, 2, 3… from the oldest value, over a total weight that starts at 1, as OpenSearch's.
#[must_use]
pub fn linear_weighted_avg(values: &[f64]) -> f64 {
    let (mut sum, mut total, mut weight) = (0.0, 1.0, 1.0);
    for value in values.iter().filter(|value| !value.is_nan()) {
        sum += value * weight;
        total += weight;
        weight += 1.0;
    }
    if values.iter().all(|value| value.is_nan()) {
        f64::NAN
    } else {
        sum / total
    }
}

/// The exponentially weighted average, the oldest value first.
#[must_use]
pub fn ewma(values: &[f64], alpha: f64) -> f64 {
    values
        .iter()
        .copied()
        .filter(|value| !value.is_nan())
        .reduce(|average, value| value * alpha + average * (1.0 - alpha))
        .unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests;
