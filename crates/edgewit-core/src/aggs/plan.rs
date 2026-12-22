//! An aggregation tree resolved against one shard's mappings: which values each aggregation reads, how they show,
//! and OpenSearch's shard-time errors (a field type an aggregation cannot use, a bad order path, a missing
//! interval or range list).

use serde_json::Value;
use tantivy::DocId;

use super::{
    request::{Agg, AggKind, Order},
    values::{Typed, Val},
};
use crate::{
    date_format::{self, Fill},
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
    search::column::Columns,
};

/// One aggregation resolved for a shard.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The `_fields` path read.
    pub path: String,
    pub typed: Typed,
    /// The `missing` value, as the field reads it.
    pub missing: Option<Val>,
    /// `range` bounds as numbers: `(from, to)`.
    pub ranges: Vec<(Option<f64>, Option<f64>)>,
    /// Extended bounds as numbers.
    pub bounds: Option<(Option<f64>, Option<f64>)>,
    /// The path of the objects a `nested` or `reverse_nested` leads to, empty for the documents; none when the shard has
    /// no such field.
    pub target: Option<String>,
    pub subs: Vec<Plan>,
}

impl Plan {
    /// Fills `values` with the values of `doc`, or the `missing` value when it has none.
    pub fn values(&self, columns: &Columns, doc: DocId, values: &mut Vec<Val>) {
        self.typed.values_into(columns, doc, values);
        if values.is_empty()
            && let Some(missing) = &self.missing
        {
            values.push(missing.clone());
        }
    }
}

/// Resolves `aggs` for a shard with `mappings`.
///
/// # Errors
///
/// OpenSearch's shard errors, to be wrapped as a search phase failure.
pub fn resolve(aggs: &[Agg], mappings: &Mappings) -> Result<Vec<Plan>, IndexError> {
    resolve_in(aggs, mappings, "")
}

/// Resolves `aggs` on the objects at `scope`, empty for documents.
fn resolve_in(aggs: &[Agg], mappings: &Mappings, scope: &str) -> Result<Vec<Plan>, IndexError> {
    aggs.iter().map(|agg| plan(agg, mappings, scope)).collect()
}

fn plan(agg: &Agg, mappings: &Mappings, scope: &str) -> Result<Plan, IndexError> {
    let path = agg.source.field.clone().unwrap_or_default();
    let field = fields::with_doc_values(mappings, &path)?;
    let typed = Typed::of(field, agg.source.format.as_deref());
    let numeric = !matches!(
        agg.kind,
        AggKind::Cardinality { .. }
            | AggKind::Terms { .. }
            | AggKind::Metric(super::request::Metric::ValueCount)
    );
    let counted = matches!(
        agg.kind,
        AggKind::Metric(super::request::Metric::ValueCount)
    );
    if numeric && matches!(typed, Typed::Keyword | Typed::Ip)
        || typed == Typed::GeoPoint && !counted
    {
        let kind = field.map_or("keyword", FieldType::name);
        return Err(IndexError::illegal_argument(format!(
            "Field [{path}] of type [{kind}] is not supported for aggregation [{}]",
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
        AggKind::Range {
            ranges: specs,
            dates,
            ..
        } => {
            if specs.is_empty() {
                return Err(IndexError::illegal_argument(format!(
                    "No [ranges] specified for the [{}] aggregation",
                    agg.name
                )));
            }
            for spec in specs {
                let format = agg.source.format.as_deref().or(date_format.as_deref());
                let at = |value: &Value| match (dates, format) {
                    (Some(zone), Some(format)) => date_bound(value, format, zone),
                    _ => Ok(number(value)),
                };
                ranges.push((
                    spec.from.as_ref().map(at).transpose()?.flatten(),
                    spec.to.as_ref().map(at).transpose()?.flatten(),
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
    let missing = match &agg.source.missing {
        Some(value) => match typed.read(value) {
            Some(missing) => Some(missing),
            None => match typed.unreadable(value) {
                Some(err) => return Err(err),
                None => None,
            },
        },
        None => None,
    };
    let typed = typed.widened(missing.as_ref());
    let (target, scope) = super::nested::target(agg, mappings, scope)?;
    Ok(Plan {
        missing,
        path,
        typed,
        ranges,
        bounds,
        target,
        subs: resolve_in(&agg.subs, mappings, scope)?,
    })
}

/// A `date_range` bound: epoch milliseconds as a number, or a date in `format` with date math (`now-1d/d`,
/// `2026-01-01||+1M`), read as local time in `zone`.
fn date_bound(
    value: &Value,
    format: &str,
    zone: &super::zone::Zone,
) -> Result<Option<f64>, IndexError> {
    let Value::String(text) = value else {
        return Ok(value.as_f64());
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let millis = crate::date_math::resolve(text, format, now, false)?;
    let millis = if text.starts_with("now") {
        millis
    } else {
        zone.to_utc(millis)
    };
    Ok(Some(super::values::to_f64(millis)))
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
