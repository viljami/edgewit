//! OpenSearch's `MovingFunctions`: what `moving_fn` scripts and the models of `moving_avg` run over a window of values. All but
//! `max` and `min` pass over `NaN`, and give `NaN` when nothing is left.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/moving-function/>

use num_traits::AsPrimitive;

/// A sum as Java's streams make it, which keeps what a plain one loses.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sum {
    exact: f64,
    lost: f64,
    plain: f64,
}

impl Sum {
    pub fn add(&mut self, value: f64) {
        self.plain += value;
        let value = value - self.lost;
        let sum = self.exact + value;
        self.lost = (sum - self.exact) - value;
        self.exact = sum;
    }

    #[must_use]
    pub fn total(self) -> f64 {
        let total = self.exact - self.lost;
        if total.is_nan() && self.plain.is_infinite() {
            self.plain
        } else {
            total
        }
    }
}

/// The sum of `values` as Java's streams make it.
#[must_use]
pub fn total(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut sum = Sum::default();
    for value in values {
        sum.add(value);
    }
    sum.total()
}

/// The `values` that count.
fn known(values: &[f64]) -> impl Iterator<Item = f64> {
    values.iter().copied().filter(|value| !value.is_nan())
}

/// The largest; `NaN` beside any `NaN`, as Java's `Math.max`.
#[must_use]
pub fn max(values: &[f64]) -> f64 {
    outermost(values, f64::max)
}

#[must_use]
pub fn min(values: &[f64]) -> f64 {
    outermost(values, f64::min)
}

fn outermost(values: &[f64], of: impl Fn(f64, f64) -> f64) -> f64 {
    if values.iter().any(|value| value.is_nan()) {
        return f64::NAN;
    }
    values.iter().copied().reduce(of).unwrap_or(f64::NAN)
}

/// 0 for no values.
#[must_use]
pub fn sum(values: &[f64]) -> f64 {
    total(known(values))
}

/// How far `values` are from their average `avg`.
#[must_use]
pub fn std_dev(values: &[f64], avg: f64) -> f64 {
    if avg.is_nan() {
        return f64::NAN;
    }
    let squares: f64 = known(values).map(|value| (value - avg).powi(2)).sum();
    (squares / count(values)).sqrt()
}

fn count(values: &[f64]) -> f64 {
    known(values).count().as_()
}

/// The plain average.
#[must_use]
pub fn unweighted_avg(values: &[f64]) -> f64 {
    let sum = known(values).fold(0.0, |sum, value| sum + value);
    let count = count(values);
    if count > 0.0 { sum / count } else { f64::NAN }
}

/// The average weighted 1, 2, 3… from the oldest value, over a total weight that starts at 1.
#[must_use]
pub fn linear_weighted_avg(values: &[f64]) -> f64 {
    let (mut sum, mut total, mut weight) = (0.0, 1.0, 1.0);
    for value in known(values) {
        sum += value * weight;
        total += weight;
        weight += 1.0;
    }
    if total > 1.0 { sum / total } else { f64::NAN }
}

/// The exponentially weighted average, the oldest value first.
#[must_use]
pub fn ewma(values: &[f64], alpha: f64) -> f64 {
    let average = known(values).reduce(|average, value| value * alpha + average * (1.0 - alpha));
    average.unwrap_or(f64::NAN)
}

/// The next value by its level, smoothed by `alpha`, without the trend that `beta` smooths: that counts from the second
/// forecast.
#[must_use]
pub fn holt(values: &[f64], alpha: f64, beta: f64) -> f64 {
    let mut known = known(values);
    let Some(mut level) = known.next() else {
        return f64::NAN;
    };
    let mut trend = 0.0;
    for value in known {
        let before = level;
        level = alpha * value + (1.0 - alpha) * (before + trend);
        trend = beta * (level - before) + (1.0 - beta) * trend;
    }
    level
}

/// How `holtWinters` smooths the level, the trend and the season, which is `period` values long.
#[derive(Debug, Clone, Copy)]
pub struct Season {
    pub alpha: f64,
    pub beta: f64,
    pub gamma: f64,
    pub period: usize,
    /// Whether the season multiplies the level instead of being added to it.
    pub multiplies: bool,
}

impl Season {
    /// The next value by its level, its trend and its season, which is not empty; `None` for less than two seasons of
    /// `values`.
    #[must_use]
    pub fn forecast(self, values: &[f64]) -> Option<f64> {
        let Self {
            alpha,
            beta,
            gamma,
            period,
            multiplies,
        } = self;
        if values.len() < period.saturating_mul(2) {
            return None;
        }
        let padding = if multiplies { 0.000_000_000_1 } else { 0.0 };
        let mut seen: Vec<f64> = known(values).map(|value| value + padding).collect();
        if seen.is_empty() {
            return Some(f64::NAN);
        }
        // Java leaves zeros behind where there was a `NaN`.
        seen.resize(values.len(), 0.0);
        let length: f64 = period.as_();
        let start = seen[..period].iter().sum::<f64>() / length;
        // The first season is a factor whether it is added or multiplied, and there is no trend yet, as in OpenSearch.
        let factor = |value: f64| {
            if start.abs() > 0.0 {
                value / start
            } else {
                0.0
            }
        };
        let mut seasonal: Vec<f64> = seen[..period].iter().copied().map(factor).collect();
        let (mut level, mut trend) = (start, 0.0);
        for value in seen.drain(period..) {
            let (before, drift) = (level, trend);
            let last = seasonal[seasonal.len() - period];
            let [of_level, of_season] = if multiplies {
                [value / last, value / (before + drift)]
            } else {
                // OpenSearch takes the trend away here.
                [value - last, value - (before - drift)]
            };
            level = alpha * of_level + (1.0 - alpha) * (before + drift);
            trend = beta * (level - before) + (1.0 - beta) * drift;
            seasonal.push(gamma * of_season + (1.0 - gamma) * last);
        }
        let last = seasonal[values.len() - period];
        Some(if multiplies {
            (level + trend) * last
        } else {
            level + trend + last
        })
    }
}
