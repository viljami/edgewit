//! Parent pipeline aggregations (M11): `derivative`, `cumulative_sum`, `moving_avg` and `moving_fn` over the
//! buckets of a `histogram` or `date_histogram`, and `bucket_script` in any bucket, computed over the reduced
//! buckets as OpenSearch's pipeline aggregators do.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/>

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::{
    body::{invalid, number, text, unknown, whole},
    request::{Agg, AggKind},
    script::Expr,
    state::{Bucket, metric_value},
    values::to_f64,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind as Json},
};

/// One pipeline aggregation: what it computes and the `buckets_path` it reads, by variable name (`_value` for a
/// single path).
#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub kind: Kind,
    pub paths: Vec<(String, String)>,
    /// `skip` (the default) or `insert_zeros`.
    pub insert_zeros: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// `unit`: the milliseconds of one unit of the x axis, to show `normalized_value`.
    Derivative {
        unit: Option<f64>,
    },
    CumulativeSum,
    MovingAvg {
        model: Model,
        window: usize,
    },
    MovingFn {
        script: Expr,
        params: HashMap<String, f64>,
        window: usize,
        shift: i64,
    },
    BucketScript {
        script: Expr,
        params: HashMap<String, f64>,
    },
}

impl Kind {
    /// The type name as the request spells it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Derivative { .. } => "derivative",
            Self::CumulativeSum => "cumulative_sum",
            Self::MovingAvg { .. } => "moving_avg",
            Self::MovingFn { .. } => "moving_fn",
            Self::BucketScript { .. } => "bucket_script",
        }
    }
}

/// Checks that every pipeline aggregation sits directly under a `histogram` or `date_histogram`, as OpenSearch's
/// request validation does.
///
/// # Errors
///
/// `action_request_validation_exception` naming the first one that does not.
pub fn check_parents(aggs: &[Agg], parent: Option<&AggKind>) -> Result<(), IndexError> {
    for agg in aggs {
        if let AggKind::Pipeline(pipeline) = &agg.kind {
            if matches!(pipeline.kind, Kind::BucketScript { .. }) {
                if parent.is_none() {
                    return Err(IndexError::of(
                        crate::error::ErrorKind::ActionRequestValidationException,
                        format!(
                            "Validation Failed: 1: bucket_script aggregation [{}] must be declared inside of \
                             another aggregation;",
                            agg.name
                        ),
                    ));
                }
                continue;
            }
            let histogram = matches!(
                parent,
                Some(AggKind::Histogram { .. } | AggKind::DateHistogram { .. })
            );
            if !histogram {
                let tail = if parent.is_none() {
                    " but doesn't have a parent"
                } else {
                    ""
                };
                return Err(IndexError::of(
                    crate::error::ErrorKind::ActionRequestValidationException,
                    format!(
                        "Validation Failed: 1: {} aggregation [{}] must have a histogram, date_histogram or \
                         auto_date_histogram as parent{tail};",
                        pipeline.kind.name(),
                        agg.name
                    ),
                ));
            }
        }
        check_parents(&agg.subs, Some(&agg.kind))?;
    }
    Ok(())
}

/// A `moving_avg` model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    Simple,
    Linear,
    Ewma { alpha: f64 },
}

/// The pipeline aggregation `name` with the body `fields`, or `None` when `name` is not one.
///
/// # Errors
///
/// OpenSearch's parse errors, and Edgewit's 400 for the options it does not have.
pub fn parse(name: &str, fields: &[&Field]) -> Result<Option<AggKind>, IndexError> {
    let Some(mut kind) = kind(name, fields)? else {
        return Ok(None);
    };
    let mut paths = Vec::new();
    let mut insert_zeros = false;
    let mut model_name = "simple".to_owned();
    let mut alpha = 0.3;
    for field in fields {
        match (field.name.as_str(), &mut kind) {
            ("buckets_path", Kind::BucketScript { .. }) if field.value.fields().is_some() => {
                for var in field.value.fields().unwrap_or_default() {
                    paths.push((var.name.clone(), text(name, var)?));
                }
            }
            ("buckets_path", _) => paths = vec![("_value".to_owned(), text(name, field)?)],
            ("script", Kind::BucketScript { .. } | Kind::MovingFn { .. }) => {}
            ("gap_policy", kind) if *kind != Kind::CumulativeSum => {
                insert_zeros = match text(name, field)?.as_str() {
                    "skip" => false,
                    "insert_zeros" => true,
                    _ => return Err(invalid(name, field)),
                };
            }
            ("window", Kind::MovingAvg { window, .. } | Kind::MovingFn { window, .. }) => {
                *window = usize::try_from(whole(name, field, 1)?).unwrap_or(usize::MAX);
            }
            ("shift", Kind::MovingFn { shift, .. }) => {
                *shift = match &field.value.kind {
                    Json::Number(value) => value.as_i64(),
                    Json::String(value) => value.trim().parse().ok(),
                    _ => None,
                }
                .ok_or_else(|| invalid(name, field))?;
            }
            ("model", Kind::MovingAvg { .. }) => model_name = text(name, field)?,
            ("settings", Kind::MovingAvg { .. }) => {
                for setting in field.value.fields().ok_or_else(|| invalid(name, field))? {
                    match setting.name.as_str() {
                        "alpha" => alpha = number(name, setting)?,
                        _ => return Err(unknown(name, setting)),
                    }
                }
            }
            ("unit", Kind::Derivative { unit }) => {
                let span = text(name, field)?;
                *unit = Some(super::body::unit_millis(&span).ok_or_else(|| invalid(name, field))?);
            }
            ("minimize" | "predict", Kind::MovingAvg { .. }) | ("unit" | "format", _) => {
                return Err(IndexError::illegal_argument(format!(
                    "[{}] of [{name}] is not supported by Edgewit",
                    field.name
                )));
            }
            _ => return Err(unknown(name, field)),
        }
    }
    match &mut kind {
        Kind::MovingAvg { model, .. } => {
            *model = match model_name.as_str() {
                "simple" => Model::Simple,
                "linear" => Model::Linear,
                "ewma" => Model::Ewma { alpha },
                other => {
                    return Err(IndexError::illegal_argument(format!(
                        "the moving_avg model [{other}] is not supported by Edgewit"
                    )));
                }
            };
        }
        Kind::MovingFn { window: 0, .. } => {
            return Err(IndexError::illegal_argument(
                "[window] must be a positive, non-zero integer.",
            ));
        }
        _ => {}
    }
    if paths.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Missing required field [buckets_path] for {name} aggregation"
        )));
    }
    Ok(Some(AggKind::Pipeline(Pipeline {
        kind,
        paths,
        insert_zeros,
    })))
}

/// The kind of pipeline aggregation `name`, with its script parsed; `None` when `name` is not one.
fn kind(name: &str, fields: &[&Field]) -> Result<Option<Kind>, IndexError> {
    Ok(Some(match name {
        "derivative" => Kind::Derivative { unit: None },
        "cumulative_sum" => Kind::CumulativeSum,
        "moving_avg" => Kind::MovingAvg {
            model: Model::Simple,
            window: 5,
        },
        "moving_fn" | "bucket_script" => {
            let field = fields
                .iter()
                .find(|field| field.name == "script")
                .ok_or_else(|| {
                    IndexError::illegal_argument(format!(
                        "Missing required field [script] for {name} aggregation"
                    ))
                })?;
            let (script, params) = super::script::parse(name, &field.value)?;
            if name == "bucket_script" {
                Kind::BucketScript { script, params }
            } else {
                Kind::MovingFn {
                    script,
                    params,
                    window: 0,
                    shift: 0,
                }
            }
        }
        _ => return Ok(None),
    }))
}

/// The pipeline values of each bucket of an aggregation whose nested aggregations are `subs`: one `(name, value)`
/// per pipeline that writes into that bucket. `keys` are the buckets' keys as numbers, for a derivative's `unit`.
#[must_use]
pub fn compute(subs: &[Agg], buckets: &[&Bucket], keys: &[f64]) -> Vec<Vec<(String, Value)>> {
    let mut outputs = vec![Vec::new(); buckets.len()];
    let mut computed: HashMap<&str, Vec<f64>> = HashMap::new();
    for agg in subs {
        let AggKind::Pipeline(pipeline) = &agg.kind else {
            continue;
        };
        let read = |path: &str| -> Vec<f64> {
            let earlier = computed.get(path);
            buckets
                .iter()
                .enumerate()
                .map(|(at, bucket)| {
                    let value = earlier.map_or_else(
                        || metric_value(subs, &bucket.subs, path),
                        |values| values[at],
                    );
                    input(bucket, pipeline, path, value)
                })
                .collect()
        };
        let values = if let Kind::BucketScript { script, params } = &pipeline.kind {
            let columns: Vec<(&str, Vec<f64>)> = pipeline
                .paths
                .iter()
                .map(|(var, path)| (var.as_str(), read(path)))
                .collect();
            (0..buckets.len())
                .map(|at| {
                    let mut vars = params.clone();
                    for (var, column) in &columns {
                        if column[at].is_nan() {
                            return None;
                        }
                        vars.insert((*var).to_owned(), column[at]);
                    }
                    Some(script.eval(&vars, &[]))
                })
                .collect()
        } else {
            let path = pipeline
                .paths
                .first()
                .map_or("_count", |(_, path)| path.as_str());
            run(&pipeline.kind, &read(path))
        };
        let unit = match pipeline.kind {
            Kind::Derivative { unit } => unit,
            _ => None,
        };
        for (at, (out, value)) in outputs.iter_mut().zip(&values).enumerate() {
            if let Some(value) = value {
                let mut shown = Map::new();
                shown.insert("value".into(), finite(*value));
                if let (Some(unit), Some(&key), Some(&last)) = (
                    unit,
                    keys.get(at),
                    at.checked_sub(1).and_then(|last| keys.get(last)),
                ) {
                    let span = (key - last) / unit;
                    if span > 0.0 {
                        shown.insert("normalized_value".into(), finite(value / span));
                    }
                }
                out.push((agg.name.clone(), Value::Object(shown)));
            }
        }
        computed.insert(
            &agg.name,
            values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect(),
        );
    }
    outputs
}

/// The value `pipeline` reads at `path` from a bucket, with OpenSearch's gap policy: a missing value, or any value of
/// an empty bucket but its document count, is `NaN` (`skip`) or 0 (`insert_zeros`; always for `cumulative_sum`).
fn input(bucket: &Bucket, pipeline: &Pipeline, path: &str, value: f64) -> f64 {
    if path == "_count" {
        return to_f64(i64::try_from(bucket.count).unwrap_or(i64::MAX));
    }
    let gap = !value.is_finite() || bucket.count == 0;
    if gap {
        if pipeline.insert_zeros || pipeline.kind == Kind::CumulativeSum {
            0.0
        } else {
            f64::NAN
        }
    } else {
        value
    }
}

/// The value each bucket gets; `None` leaves the bucket without one.
fn run(kind: &Kind, inputs: &[f64]) -> Vec<Option<f64>> {
    match kind {
        Kind::Derivative { .. } => {
            let mut last = None;
            inputs
                .iter()
                .map(|&value| last.replace(value).map(|previous: f64| value - previous))
                .collect()
        }
        Kind::CumulativeSum => {
            let mut sum = 0.0;
            inputs
                .iter()
                .map(|&value| {
                    if value.is_finite() {
                        sum += value;
                    }
                    Some(sum)
                })
                .collect()
        }
        Kind::MovingFn {
            script,
            params,
            window,
            shift,
        } => {
            let values: Vec<f64> = inputs
                .iter()
                .copied()
                .filter(|value| !value.is_nan())
                .collect();
            let clamp = |at: i64| usize::try_from(at.max(0)).unwrap_or(0).min(values.len());
            let width = i64::try_from(*window).unwrap_or(i64::MAX);
            let mut index = 0_i64;
            inputs
                .iter()
                .map(|value| {
                    if value.is_nan() {
                        return None;
                    }
                    let from = clamp(index.saturating_sub(width).saturating_add(*shift));
                    let to = clamp(index.saturating_add(*shift));
                    index += 1;
                    Some(script.eval(params, &values[from.min(to)..to]))
                })
                .collect()
        }
        Kind::BucketScript { .. } => vec![None; inputs.len()],
        Kind::MovingAvg { model, window } => {
            let mut seen: Vec<f64> = Vec::new();
            inputs
                .iter()
                .map(|&value| {
                    if value.is_nan() {
                        return None;
                    }
                    let average = (!seen.is_empty()).then(|| model.next(&seen));
                    seen.push(value);
                    if seen.len() > *window {
                        seen.remove(0);
                    }
                    average
                })
                .collect()
        }
    }
}

impl Model {
    /// The model's average of `values`, oldest first, as OpenSearch's `MovAvgModel::next`.
    fn next(self, values: &[f64]) -> f64 {
        match self {
            Self::Simple => super::moving::unweighted_avg(values),
            Self::Linear => super::moving::linear_weighted_avg(values),
            Self::Ewma { alpha } => super::moving::ewma(values, alpha),
        }
    }
}

fn finite(value: f64) -> Value {
    if value.is_finite() {
        serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
    } else {
        Value::Null
    }
}

#[cfg(test)]
mod tests;
