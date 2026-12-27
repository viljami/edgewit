//! `extended_stats` (M11): the statistics it adds to `stats`, as OpenSearch's `InternalExtendedStats` computes and
//! writes them.
//! <https://docs.opensearch.org/3.10/aggregations/metric/extended-stats/>

use serde_json::{Map, Value};

use super::values::to_f64;

/// `value` as text under `name`: a boolean's variance as a JSON boolean, for one; `None` for a plain number.
pub type Text<'a> = &'a dyn Fn(&str, f64) -> Option<Value>;

/// The statistics `extended_stats` adds to `stats`, as OpenSearch's `InternalExtendedStats` writes them: all
/// `null` without values, and each as `text` shows it.
pub fn fields(
    out: &mut Map<String, Value>,
    (count, sum, squares): (u64, f64, f64),
    sigma: Option<f64>,
    text: Text<'_>,
) {
    let n = to_f64(i64::try_from(count).unwrap_or(i64::MAX));
    let shown = |out: &mut Map<String, Value>,
                 texts: &mut Map<String, Value>,
                 name: &str,
                 stat: &str,
                 suffix: &str| {
        let value = value(stat, n, sum, squares, sigma).filter(|_| count > 0);
        out.insert(
            name.into(),
            value.map_or(Value::Null, super::render::measured),
        );
        if let Some(text) = value.and_then(|value| text(stat, value)) {
            texts.insert(format!("{name}{suffix}"), text);
        }
    };
    let mut texts = Map::new();
    for stat in [
        "sum_of_squares",
        "variance",
        "variance_population",
        "variance_sampling",
        "std_deviation",
        "std_deviation_population",
        "std_deviation_sampling",
    ] {
        shown(out, &mut texts, stat, stat, "_as_string");
    }
    let mut bounds = Map::new();
    let mut bound_texts = Map::new();
    for (name, stat) in [
        ("upper", "std_upper"),
        ("lower", "std_lower"),
        ("upper_population", "std_upper_population"),
        ("lower_population", "std_lower_population"),
        ("upper_sampling", "std_upper_sampling"),
        ("lower_sampling", "std_lower_sampling"),
    ] {
        shown(&mut bounds, &mut bound_texts, name, stat, "");
    }
    out.insert("std_deviation_bounds".into(), Value::Object(bounds));
    out.extend(texts);
    if !bound_texts.is_empty() {
        out.insert(
            "std_deviation_bounds_as_string".into(),
            Value::Object(bound_texts),
        );
    }
}

/// One of `extended_stats`' own statistics by the name a buckets path uses, from `n` values, their `sum` and the
/// sum of their `squares`; `None` for a name that is not one of them.
#[must_use]
pub fn value(stat: &str, n: f64, sum: f64, squares: f64, sigma: Option<f64>) -> Option<f64> {
    let spread = squares - sum * sum / n;
    // `max(0.0)` would hide the `NaN` of a sum that is too large, or of the sampling variance of one value.
    let variance = |of: f64| if spread / of < 0.0 { 0.0 } else { spread / of };
    let (population, sampling) = (variance(n), variance(n - 1.0));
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
