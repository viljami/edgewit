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
    let (level, _) = level_and_trend(values, alpha, beta);
    level
}

/// The next `count` values by their level and trend.
#[must_use]
pub fn holt_forecast(values: &[f64], alpha: f64, beta: f64, count: usize) -> Vec<f64> {
    let (level, trend) = level_and_trend(values, alpha, beta);
    (0..count)
        .map(|at| {
            let at: f64 = at.as_();
            level + at * trend
        })
        .collect()
}

fn level_and_trend(values: &[f64], alpha: f64, beta: f64) -> (f64, f64) {
    let mut known = known(values);
    let Some(mut level) = known.next() else {
        return (f64::NAN, f64::NAN);
    };
    let mut trend = 0.0;
    for value in known {
        let before = level;
        level = alpha * value + (1.0 - alpha) * (before + trend);
        trend = beta * (level - before) + (1.0 - beta) * trend;
    }
    (level, trend)
}

/// How `holtWinters` smooths the level, the trend and the season, which is `period` values long.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Season {
    pub alpha: f64,
    pub beta: f64,
    pub gamma: f64,
    pub period: i32,
    /// Whether the season multiplies the level instead of being added to it.
    pub multiplies: bool,
    /// Whether a multiplied season gets a little more than each value, so that nothing is divided by 0.
    pub pads: bool,
}

/// The Java class of what stops a forecast, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfit(pub &'static str, pub String);

impl Season {
    /// The next `count` values by their level, their trend and their season.
    ///
    /// # Errors
    ///
    /// Java's exceptions for `values` of less than two seasons, and for a season without a length.
    pub fn forecast(self, values: &[f64], count: usize) -> Result<Vec<f64>, Unfit> {
        let Self {
            alpha,
            beta,
            gamma,
            multiplies,
            pads,
            ..
        } = self;
        let length = values.len();
        let needed = self.period.wrapping_mul(2);
        if usize::try_from(needed).is_ok_and(|needed| length < needed) {
            let period = self.period;
            let why = format!(
                "Holt-Winters aggregation requires at least (2 * period == 2 * {period} == {needed}) data-points to \
                 function.  Only [{length}] were provided."
            );
            return Err(Unfit("IllegalArgumentException", why));
        }
        let padding = if multiplies && pads {
            0.000_000_000_1
        } else {
            0.0
        };
        let mut seen: Vec<f64> = known(values).map(|value| value + padding).collect();
        if seen.is_empty() {
            return Ok(vec![f64::NAN; count]);
        }
        // Twice a very long season is less than 0 in Java, so that it gets here.
        let period = usize::try_from(self.period).ok();
        let Some(period) = period.filter(|period| *period <= length) else {
            let why = format!("Index {} out of bounds for length {length}", self.period);
            return Err(Unfit("ArrayIndexOutOfBoundsException", why));
        };
        if period == 0 {
            return Err(Unfit("ArithmeticException", "/ by zero".to_owned()));
        }
        // Java leaves zeros behind where there was a `NaN`.
        seen.resize(length, 0.0);
        let count_of_season: f64 = period.as_();
        let start = seen[..period].iter().sum::<f64>() / count_of_season;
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
        let last = &seasonal[length - period..];
        let forecast = |(at, season): (usize, &f64)| {
            let at: f64 = at.as_();
            let straight = level + at * trend;
            if multiplies {
                straight * season
            } else {
                straight + season
            }
        };
        Ok((1..=count).zip(last.iter().cycle()).map(forecast).collect())
    }
}
