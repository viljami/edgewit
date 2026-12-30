//! `buckets_path`: `agg>agg>metric`, where the last step may name one of the metric's values (`stats.max`,
//! `percentiles[50.0]`) and any step one bucket of a `filters` or `terms` (`filters['name']`).
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/#buckets-path-syntax>

use serde_json::{Map, Value};

use super::{
    Kind, Sibling,
    buckets::{count, has_dates, keyed},
    class, of,
};
use crate::{
    aggs::{
        composite, points,
        render::java_double,
        request::{Agg, AggKind, Measures, Metric},
    },
    error::{ErrorKind, IndexError},
};

/// One step of a path: the aggregation it names, and the bucket or value of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    pub name: String,
    pub key: Option<String>,
}

/// The steps of `path`.
///
/// # Errors
///
/// OpenSearch's `aggregation_execution_exception` for a step with a bracket or a point and nothing around it, and its
/// `illegal_argument_exception` for a path without steps.
pub(super) fn steps(path: &str) -> Result<Vec<Step>, IndexError> {
    let elements: Vec<&str> = path
        .split('>')
        .map(str::trim)
        .filter(|element| !element.is_empty())
        .collect();
    let invalid = |element: &str| {
        IndexError::of(
            ErrorKind::AggregationExecutionException,
            format!("Invalid path element [{element}] in path [{path}]"),
        )
    };
    let last = elements.len();
    let steps = elements.into_iter().zip(1..).map(|(element, at)| {
        let (name, key) = if let Some((name, key)) = element.rsplit_once('[') {
            let key = key.strip_suffix(']').filter(|key| !key.is_empty());
            (name, Some(key.ok_or_else(|| invalid(element))?))
        } else if let Some((name, stat)) = element.rsplit_once('.')
            && at == last
        {
            (name, Some(stat).filter(|stat| !stat.is_empty()))
        } else {
            (element, None)
        };
        if name.is_empty() || key.is_none() && element.ends_with('.') && at == last {
            return Err(invalid(element));
        }
        Ok(Step {
            name: name.to_owned(),
            key: key.map(str::to_owned),
        })
    });
    let steps = steps.collect::<Result<Vec<_>, _>>()?;
    if steps.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Invalid path [{path}]"
        )));
    }
    Ok(steps)
}

/// A path as the names OpenSearch walks: each step, and its key after it.
#[derive(Debug, Clone)]
pub(super) struct Path(Vec<String>);

/// What a path leads to in a bucket.
enum Found {
    Number(f64),
    /// Nothing: the bucket has no such aggregation, such as a derivative in the first bucket.
    Nothing,
    /// A metric with several values.
    Several,
    /// Something else, by the name of its Java class.
    Other(&'static str),
}

impl Path {
    pub fn read(path: &str) -> Result<Self, IndexError> {
        let steps = steps(path)?;
        let names = steps
            .into_iter()
            .flat_map(|step| std::iter::once(step.name).chain(step.key));
        Ok(Self(names.collect()))
    }

    /// The path without its first name, which a sibling pipeline finds its buckets by.
    pub fn split(mut self) -> (String, Self) {
        let first = self.0.remove(0);
        (first, self)
    }

    /// The number the path leads to in `bucket`, one of `parent` whose sub-aggregations are `subs`: `None` when there is
    /// no such result, and for a gap what `insert_zeros` says, 0 or `NaN`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `aggregation_execution_exception` for a path to anything but one number.
    pub fn value(
        &self,
        (parent, subs): (&Agg, &[Agg]),
        bucket: &Map<String, Value>,
        insert_zeros: bool,
    ) -> Result<Option<f64>, IndexError> {
        let name = self.0.first().unwrap_or(&parent.name);
        let wanted = "buckets_path must reference either a number value or a single value numeric metric aggregation";
        let error = |what: String| {
            IndexError::of(
                ErrorKind::AggregationExecutionException,
                format!("{wanted}, {what}"),
            )
        };
        let value = match within(Some(parent), subs, bucket, &self.0)? {
            Found::Number(value) => value,
            Found::Nothing => return Ok(None),
            Found::Several => {
                return Err(error(format!(
                    "but [{name}] contains multiple values. Please specify which to use."
                )));
            }
            Found::Other(class) => {
                return Err(error(format!("got: [{class}] at aggregation [{name}]")));
            }
        };
        let is_count = matches!(self.0.as_slice(), [only] if only == "_count");
        let is_gap = !value.is_finite() || count(bucket) == 0.0 && !is_count;
        Ok(Some(match (is_gap, insert_zeros) {
            (false, _) => value,
            (true, true) => 0.0,
            (true, false) => f64::NAN,
        }))
    }
}

/// What `path` leads to in `bucket`; `parent` has the bucket's key, when it is one of several.
fn within(
    parent: Option<&Agg>,
    subs: &[Agg],
    bucket: &Map<String, Value>,
    path: &[String],
) -> Result<Found, IndexError> {
    let (name, rest) = match path {
        [] => return Ok(Found::Other("Bucket")),
        [name, rest @ ..] => (name.as_str(), rest),
    };
    match (name, parent) {
        ("_count", _) if rest.is_empty() => return Ok(Found::Number(count(bucket))),
        ("_key", Some(parent)) if rest.is_empty() => {
            return Ok(match bucket.get("key") {
                Some(Value::Number(_)) if has_dates(parent) => Found::Other("ZonedDateTime"),
                Some(Value::Number(key)) => Found::Number(key.as_f64().unwrap_or(f64::NAN)),
                Some(Value::Array(_)) => Found::Other("ArrayList"),
                Some(Value::Object(_)) => Found::Other("ArrayMap"),
                _ => Found::Other("String"),
            });
        }
        _ => {}
    }
    let agg = subs
        .iter()
        .find(|agg| agg.name == name && !composite::is_chain(agg));
    match (agg, bucket.get(name)) {
        (Some(agg), Some(result)) => of_agg(agg, composite::subs_of(subs, agg), result, rest),
        _ => Ok(Found::Nothing),
    }
}

/// What the last script of a `scripted_metric` made, `value`.
fn made(value: Option<&Value>) -> Found {
    match value {
        Some(Value::Number(number)) => Found::Number(number.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(_)) => Found::Other("String"),
        Some(Value::Bool(_)) => Found::Other("Boolean"),
        Some(Value::Array(_)) => Found::Other("ArrayList"),
        Some(Value::Object(_)) => Found::Other("HashMap"),
        Some(Value::Null) | None => Found::Other("null"),
    }
}

/// What `path` leads to in `result`, the result of `agg`.
fn of_agg(agg: &Agg, subs: &[Agg], result: &Value, path: &[String]) -> Result<Found, IndexError> {
    let number =
        |value: Option<&Value>| Found::Number(value.and_then(Value::as_f64).unwrap_or(f64::NAN));
    if let AggKind::Scripted(_) = agg.kind {
        return match path {
            [] => Ok(Found::Other("InternalScriptedMetric")),
            [only] if only == "value" => Ok(made(result.get("value"))),
            _ => Err(IndexError::illegal_argument(format!(
                "path not supported for [{}]: [{}]",
                agg.name,
                path.join(", ")
            ))),
        };
    }
    match values(agg) {
        Values::One => {
            return match path {
                [] => Ok(number(result.get("value"))),
                [only] if only == "value" => Ok(number(result.get("value"))),
                _ => Err(IndexError::illegal_argument(format!(
                    "path not supported for [{}]: [{}]",
                    agg.name,
                    path.join(", ")
                ))),
            };
        }
        Values::Stats { is_extended } => {
            return match path {
                [] => Ok(Found::Several),
                [stat, ..] => match stats_field(stat, is_extended) {
                    Some((None, field)) => Ok(number(result.get(field))),
                    Some((Some(object), field)) => Ok(number(
                        result.get(object).and_then(|inner| inner.get(field)),
                    )),
                    None => Err(IndexError::illegal_argument(format!(
                        "[{}] has no value [{stat}]",
                        agg.name
                    ))),
                },
            };
        }
        Values::Percentiles => {
            let Some(percent) = path.first() else {
                return Ok(Found::Several);
            };
            return percentile(result, percent).ok_or_else(|| {
                IndexError::illegal_argument(format!(
                    "the path to [{percent}] of [{}] is not supported by Edgewit: it is not in its [percents]",
                    agg.name
                ))
            });
        }
        Values::None => {}
    }
    if let AggKind::GeoBounds { .. } | AggKind::GeoCentroid = agg.kind {
        return match path {
            [] => Ok(Found::Other(class::result(agg, result))),
            [key, ..] => match points::value(result, key) {
                Some(value) => Ok(Found::Number(value)),
                None => Err(IndexError::illegal_argument(format!(
                    "Found unknown path element [{key}] in [{}]",
                    agg.name
                ))),
            },
        };
    }
    if let AggKind::Matrix(_) = agg.kind {
        return super::super::matrix::led_to(agg, path).map(Found::Other);
    }
    if agg.kind.is_single() {
        return match (path, result) {
            ([], _) => Ok(Found::Other(class::result(agg, result))),
            (path, Value::Object(bucket)) => within(None, subs, bucket, path),
            _ => Ok(Found::Nothing),
        };
    }
    let Some(name) = path.first() else {
        return Ok(Found::Other(class::result(agg, result)));
    };
    let buckets = keyed(result);
    if name == "_bucket_count" {
        let count = i64::try_from(buckets.len()).unwrap_or(i64::MAX);
        return Ok(Found::Number(crate::aggs::values::to_f64(count)));
    }
    let key = name
        .strip_prefix('\'')
        .and_then(|key| key.strip_suffix('\''));
    match key {
        Some(key) => match buckets.into_iter().find(|(text, _)| text == key) {
            Some((_, bucket)) => within(Some(agg), subs, bucket, &path[1..]),
            None => Ok(Found::Nothing),
        },
        None => Ok(Found::Other("Object[]")),
    }
}

/// How many values an aggregation without buckets shows.
enum Values {
    One,
    Stats {
        is_extended: bool,
    },
    Percentiles,
    /// Buckets or hits instead.
    None,
}

fn values(agg: &Agg) -> Values {
    match (&agg.kind, of(agg).map(|pipeline| &pipeline.kind)) {
        (AggKind::Metric(Metric::Stats), _) | (_, Some(Kind::Sibling(Sibling::Stats))) => {
            Values::Stats { is_extended: false }
        }
        (AggKind::Metric(Metric::ExtendedStats), _)
        | (_, Some(Kind::Sibling(Sibling::ExtendedStats { .. }))) => {
            Values::Stats { is_extended: true }
        }
        (AggKind::Percentiles { .. }, _)
        | (_, Some(Kind::Sibling(Sibling::Percentiles { .. }))) => Values::Percentiles,
        _ if agg.kind.measures() == Measures::One => Values::One,
        (_, Some(_)) => Values::One,
        _ => Values::None,
    }
}

/// Where a `stats` or `extended_stats` result shows the value a path calls `name`: an object in it, and the field.
fn stats_field(name: &str, is_extended: bool) -> Option<(Option<&'static str>, &str)> {
    if let Some(bound) = name.strip_prefix("std_") {
        let is_bound = matches!(
            bound,
            "upper"
                | "lower"
                | "upper_population"
                | "lower_population"
                | "upper_sampling"
                | "lower_sampling"
        );
        if is_bound && is_extended {
            return Some((Some("std_deviation_bounds"), bound));
        }
    }
    let own = [
        "sum_of_squares",
        "variance",
        "variance_population",
        "variance_sampling",
        "std_deviation",
        "std_deviation_population",
        "std_deviation_sampling",
    ];
    let is_known =
        ["count", "min", "max", "avg", "sum"].contains(&name) || is_extended && own.contains(&name);
    is_known.then_some((None, name))
}

/// The value at `percent` in a percentiles `result`, by key or as a list; `None` when it does not show it.
fn percentile(result: &Value, percent: &str) -> Option<Found> {
    let percent: f64 = percent.parse().ok()?;
    let value = match result.get("values")? {
        Value::Object(values) => values.get(&java_double(percent))?,
        Value::Array(values) => values
            .iter()
            .find(|value| value.get("key").and_then(Value::as_f64) == Some(percent))?
            .get("value")?,
        _ => return None,
    };
    Some(Found::Number(value.as_f64().unwrap_or(f64::NAN)))
}
