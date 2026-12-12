//! An aggregation tree resolved against one shard's mappings: which values each aggregation reads, how they show,
//! and OpenSearch's shard-time errors (a field type an aggregation cannot use, a bad order path, a missing
//! interval or range list).

use serde_json::Value;

use super::{
    request::{Agg, AggKind, Order},
    values::Typed,
};
use crate::{
    date_format::{self, Fill},
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
};

/// One aggregation resolved for a shard.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The `_fields` path read.
    pub path: String,
    pub typed: Typed,
    /// The `missing` value, as the field reads it.
    pub missing: Option<super::values::Val>,
    /// `range` bounds as numbers: `(from, to)`.
    pub ranges: Vec<(Option<f64>, Option<f64>)>,
    /// Extended bounds as numbers.
    pub bounds: Option<(Option<f64>, Option<f64>)>,
    pub subs: Vec<Plan>,
}

/// Resolves `aggs` for a shard with `mappings`.
///
/// # Errors
///
/// OpenSearch's shard errors, to be wrapped as a search phase failure.
pub fn resolve(aggs: &[Agg], mappings: &Mappings) -> Result<Vec<Plan>, IndexError> {
    aggs.iter().map(|agg| plan(agg, mappings)).collect()
}

fn plan(agg: &Agg, mappings: &Mappings) -> Result<Plan, IndexError> {
    let path = agg.source.field.clone().unwrap_or_default();
    let field = fields::lookup(mappings, &path);
    if matches!(field, Some(FieldType::Text(_))) {
        return Err(fields::fielddata_disabled(&path));
    }
    let typed = Typed::of(field, agg.source.format.as_deref());
    let numeric = !matches!(
        agg.kind,
        AggKind::Cardinality
            | AggKind::Terms { .. }
            | AggKind::Metric(super::request::Metric::ValueCount)
    );
    if numeric && typed == Typed::Keyword {
        return Err(IndexError::illegal_argument(format!(
            "Field [{path}] of type [keyword] is not supported for aggregation [{}]",
            agg.kind.name()
        )));
    }
    let date_format = match field {
        Some(field @ FieldType::Date(_)) => Some(fields::date_format(field).to_owned()),
        _ => None,
    };
    let number = |value: &Value| bound(value, date_format.as_deref());
    let mut ranges = Vec::new();
    let mut bounds = None;
    match &agg.kind {
        AggKind::Histogram { interval, .. } if *interval <= 0.0 => {
            return Err(IndexError::illegal_argument(format!(
                "interval must be positive, got: {}",
                super::render::java_double(*interval)
            )));
        }
        AggKind::DateHistogram { interval: None, .. } => {
            return Err(IndexError::illegal_argument(
                "Invalid interval specified, must be non-null and non-empty",
            ));
        }
        AggKind::Range { ranges: specs, .. } => {
            if specs.is_empty() {
                return Err(IndexError::illegal_argument(format!(
                    "No [ranges] specified for the [{}] aggregation",
                    agg.name
                )));
            }
            for spec in specs {
                ranges.push((
                    spec.from.as_ref().and_then(number),
                    spec.to.as_ref().and_then(number),
                ));
            }
        }
        AggKind::Terms { order, .. } => check_order(agg, order)?,
        _ => {}
    }
    if let AggKind::Histogram {
        bounds: Some((min, max)),
        ..
    }
    | AggKind::DateHistogram {
        bounds: Some((min, max)),
        ..
    } = &agg.kind
    {
        bounds = Some((number(min), number(max)));
    }
    Ok(Plan {
        missing: agg
            .source
            .missing
            .as_ref()
            .and_then(|value| typed.read(value)),
        path,
        typed,
        ranges,
        bounds,
        subs: resolve(&agg.subs, mappings)?,
    })
}

/// A bound as a number: a date in the field's format (or date math), or a number.
fn bound(value: &Value, date_format: Option<&str>) -> Option<f64> {
    if let (Some(format), Value::String(text)) = (date_format, value) {
        let millis = date_format::parse(format, text, Fill::Start)?;
        return super::values::to_f64(millis).into();
    }
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// OpenSearch's error for an order on an aggregation that does not exist.
fn check_order(agg: &Agg, order: &[Order]) -> Result<(), IndexError> {
    for entry in order {
        if let Order::Metric { path, .. } = entry {
            let name = path.split(['.', '>', '[']).next().unwrap_or_default();
            if !agg.subs.iter().any(|sub| sub.name == name) {
                return Err(IndexError::of(
                    ErrorKind::AggregationExecutionException,
                    format!(
                        "Invalid aggregation order path [{path}]. The provided aggregation [{name}] either does not \
                         exist, or is a pipeline aggregation and cannot be used to sort the buckets."
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Every `_fields` path the plans read.
#[must_use]
pub fn paths(plans: &[Plan]) -> Vec<String> {
    let mut out = Vec::new();
    for plan in plans {
        if !plan.path.is_empty() && !out.contains(&plan.path) {
            out.push(plan.path.clone());
        }
        for path in paths(&plan.subs) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}
