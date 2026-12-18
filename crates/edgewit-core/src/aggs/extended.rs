//! `extended_stats` (M11): the statistics it adds to `stats`, as OpenSearch's `InternalExtendedStats` computes and
//! writes them.
//! <https://docs.opensearch.org/3.10/aggregations/metric/extended-stats/>

use serde_json::{Map, Value};

use super::values::to_f64;

/// The statistics `extended_stats` adds to `stats`, as OpenSearch's `InternalExtendedStats` writes them: all
/// `null` without values.
pub fn fields(
    out: &mut Map<String, Value>,
    count: u64,
    sum: f64,
    squares: f64,
    sigma: Option<f64>,
) {
    let n = to_f64(i64::try_from(count).unwrap_or(i64::MAX));
    let value = |stat: &str| {
        if count == 0 {
            Value::Null
        } else {
            value(stat, n, sum, squares, sigma).map_or(Value::Null, super::render::number)
        }
    };
    for stat in [
        "sum_of_squares",
        "variance",
        "variance_population",
        "variance_sampling",
        "std_deviation",
        "std_deviation_population",
        "std_deviation_sampling",
    ] {
        out.insert(stat.into(), value(stat));
    }
    let mut bounds = Map::new();
    for (name, stat) in [
        ("upper", "std_upper"),
        ("lower", "std_lower"),
        ("upper_population", "std_upper_population"),
        ("lower_population", "std_lower_population"),
        ("upper_sampling", "std_upper_sampling"),
        ("lower_sampling", "std_lower_sampling"),
    ] {
        bounds.insert(name.into(), value(stat));
    }
    out.insert("std_deviation_bounds".into(), Value::Object(bounds));
}

/// One of `extended_stats`' own statistics by the name a buckets path uses, from `n` values, their `sum` and the
/// sum of their `squares`; `None` for a name that is not one of them.
#[must_use]
pub fn value(stat: &str, n: f64, sum: f64, squares: f64, sigma: Option<f64>) -> Option<f64> {
    let population = ((squares - sum * sum / n) / n).max(0.0);
    let sampling = ((squares - sum * sum / n) / (n - 1.0)).max(0.0);
    let avg = sum / n;
    let sigma = sigma.unwrap_or(2.0);
    Some(match stat {
        "sum_of_squares" => squares,
        "variance" | "variance_population" => population,
        "variance_sampling" => sampling,
        "std_deviation" | "std_deviation_population" => population.sqrt(),
        "std_deviation_sampling" => sampling.sqrt(),
        "std_upper" | "std_upper_population" => avg + population.sqrt() * sigma,
        "std_lower" | "std_lower_population" => avg - population.sqrt() * sigma,
        "std_upper_sampling" => avg + sampling.sqrt() * sigma,
        "std_lower_sampling" => avg - sampling.sqrt() * sigma,
        _ => return None,
    })
}
