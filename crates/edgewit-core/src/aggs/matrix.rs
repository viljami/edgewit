//! `matrix_stats` (ADR 0391): how numbers spread, and how each two of them go together.
//! <https://docs.opensearch.org/3.10/aggregations/metric/matrix-stats/>

use serde_json::{Map, Value, json};
use tantivy::DocId;

use super::{
    plan::Plan,
    reader::Reader,
    render::measured,
    request::{Agg, AggKind, Source},
    values::{Typed, Val},
};
use crate::{
    breaker,
    error::{ErrorKind, IndexError},
    fields, java_hash,
    json_tree::{Kind, Node},
    mapping::Mappings,
    search::{function_score::decay::Mode, params},
};
use moments::Moments;

/// What a request asks for. Each field is read by an aggregation inside it, which the request cannot name and the response
/// does not show, as the weights of a `weighted_avg` are.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    /// Each field once, in the order of their names.
    pub fields: Vec<Source>,
    /// What several values of a document make.
    mode: Mode,
}

/// The aggregation that the request `called` so.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a parameter it does not take, and its `illegal_argument_exception` for an unknown
/// `mode`.
pub(super) fn parse(called: &str, node: &Node) -> Result<AggKind, IndexError> {
    let mut names: Vec<String> = Vec::new();
    let mut missing: Vec<(&str, Value)> = Vec::new();
    let mut mode = Mode::Avg;
    for field in node.fields().unwrap_or_default() {
        let refused = |value: &Node, more: &str| {
            let (token, name) = (value.token(), &field.name);
            let why = format!("Unexpected token {token} [{name}] in [{called}].{more}");
            Err(IndexError::parsing(why, value.pos))
        };
        let scripts = " Multi-field aggregations do not support scripts.";
        match (field.name.as_str(), &field.value.kind) {
            ("fields", Kind::String(name)) => names = vec![name.clone()],
            ("fields", Kind::Array(items)) => {
                names.clear();
                for item in items {
                    match &item.kind {
                        Kind::String(name) => names.push(name.clone()),
                        _ => return refused(item, ""),
                    }
                }
            }
            // OpenSearch reads it, and shows numbers as they are.
            ("format", Kind::String(_)) => {}
            ("mode", Kind::String(name)) => mode = Mode::parse(name)?,
            ("missing", Kind::Object(values)) => {
                missing.clear();
                for of in values {
                    if !matches!(of.value.kind, Kind::Null) {
                        params::text(&of.value)?;
                        missing.push((&of.name, of.value.to_value()));
                    }
                }
            }
            ("value_type" | "valueType", Kind::String(_))
            | ("script", Kind::Object(_) | Kind::Array(_)) => {
                return refused(&field.value, scripts);
            }
            _ => return refused(&field.value, ""),
        }
    }
    names.sort();
    names.dedup();
    let source = |name: String| Source {
        missing: missing
            .iter()
            .find(|(field, _)| *field == name)
            .map(|(_, value)| value.clone()),
        field: Some(name),
        ..Source::default()
    };
    Ok(AggKind::Matrix(Box::new(Matrix {
        fields: names.into_iter().map(source).collect(),
        mode,
    })))
}

/// The aggregations inside that read the fields.
pub(super) fn readers(matrix: &Matrix) -> impl Iterator<Item = Agg> {
    matrix.fields.iter().map(super::weighted::weight)
}

/// Refuses a field of `agg` that has no numbers.
///
/// # Errors
///
/// OpenSearch's `aggregation_execution_exception`; its text names the Java object that reads the field.
pub(super) fn check(agg: &Agg, mappings: &Mappings) -> Result<(), IndexError> {
    let AggKind::Matrix(_) = &agg.kind else {
        return Ok(());
    };
    for source in agg.subs.iter().map(|sub| &sub.source) {
        let path = source.field.as_deref().unwrap_or_default();
        let field = fields::with_doc_values(mappings, path)?;
        let is_refused = match Typed::of(field, None) {
            Typed::Unmapped => source.missing.is_some(),
            Typed::Keyword
            | Typed::Ip
            | Typed::GeoPoint
            | Typed::Shape
            | Typed::Sketch
            | Typed::Range => true,
            _ => false,
        };
        if is_refused {
            let kind = field.map_or("keyword", |field| {
                fields::mapped_name(mappings, path, field)
            });
            let name = &agg.name;
            let why = format!(
                "Field [{path}] of type [{kind}] is not supported for aggregation [{name}]"
            );
            return Err(IndexError::of(
                ErrorKind::AggregationExecutionException,
                why,
            ));
        }
    }
    Ok(())
}

/// What the `path` of a pipeline leads to in the result of `agg`, by the name of its Java class: never one number.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a path to nothing.
pub(super) fn led_to(agg: &Agg, path: &[String]) -> Result<&'static str, IndexError> {
    const PARTS: [&str; 7] = [
        "counts",
        "means",
        "variances",
        "skewness",
        "kurtosis",
        "covariance",
        "correlation",
    ];
    let name = &agg.name;
    let why = match path {
        [] => return Ok("InternalMatrixStats"),
        [part] if PARTS.contains(&part.as_str()) => return Ok("UnmodifiableMap"),
        [part] => format!("Found unknown path element [{part}] in [{name}]"),
        _ => format!("path not supported for [{name}]: [{}]", path.join(", ")),
    };
    Err(IndexError::illegal_argument(why))
}

/// What the documents seen so far had in the fields.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Seen {
    /// Which of the fields the index has.
    fields: Vec<u32>,
    moments: Moments,
    /// Whether another shard had other ones.
    is_mixed: bool,
}

impl Seen {
    /// Adds `doc`, read through `readers` as `plans` say, unless a field that the index has is missing in it.
    pub fn see(&mut self, matrix: &Matrix, plans: &[Plan], readers: &mut [Reader], doc: DocId) {
        let has_field = |plan: &Plan| plan.typed != Typed::Unmapped;
        let mut values = Vec::with_capacity(plans.len());
        for (plan, reader) in plans
            .iter()
            .zip(readers)
            .filter(|(plan, _)| has_field(plan))
        {
            reader.read_values(plan, doc);
            let numbers: Vec<f64> = reader.values.iter().filter_map(Val::number).collect();
            if numbers.is_empty() {
                return;
            }
            let value = matrix.mode.select(numbers);
            // OpenSearch marks a missing value so.
            if value == f64::NEG_INFINITY {
                return;
            }
            values.push(value);
        }
        if values.is_empty() {
            return;
        }
        if self.fields.is_empty() {
            let has = (0..).zip(plans).filter(|(_, plan)| has_field(plan));
            self.fields = has.map(|(at, _)| at).collect();
            breaker::grew(Moments::size(values.len()));
        }
        self.moments.add(&values);
    }

    pub fn merge(&mut self, other: Self) {
        if other.fields.is_empty() {
            return;
        }
        if self.fields.is_empty() {
            *self = other;
            return;
        }
        self.is_mixed |= other.is_mixed || self.fields != other.fields;
        if !self.is_mixed {
            self.moments.merge(&other.moments);
        }
    }

    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when the shards do not have the same of the fields.
    pub fn shown(&self, matrix: &Matrix) -> Result<Value, IndexError> {
        if self.is_mixed {
            let why = "Cannot merge RunningStats with different fieldNames";
            return Err(IndexError::illegal_argument(why).in_reduce());
        }
        let count = self.moments.count;
        let mut out = Map::new();
        out.insert("doc_count".into(), count.into());
        let names = self.fields.iter().filter_map(|at| {
            let source = matrix.fields.get(*at as usize)?;
            source.field.as_deref()
        });
        let names: Vec<&str> = names.collect();
        let row = |of: &dyn Fn(usize) -> f64| -> Value {
            let row = names.iter().enumerate();
            let row = row.map(|(at, name)| ((*name).to_owned(), measured(of(at))));
            Value::Object(row.collect())
        };
        let mut fields: Vec<(&str, Value)> = names
            .iter()
            .enumerate()
            .map(|(at, name)| {
                let spread = self.moments.spread(at);
                let field = json!({
                    "name": name,
                    "count": count,
                    "mean": measured(spread.mean),
                    "variance": measured(spread.variance),
                    "skewness": measured(spread.skewness),
                    "kurtosis": measured(spread.kurtosis),
                    "covariance": row(&|other| self.moments.covariance(at, other)),
                    "correlation": row(&|other| self.moments.correlation(at, other)),
                });
                (*name, field)
            })
            .collect();
        java_hash::in_map_order(&mut fields, |(name, _)| name);
        if !fields.is_empty() {
            let fields = fields.into_iter().map(|(_, field)| field);
            out.insert("fields".into(), fields.collect());
        }
        Ok(Value::Object(out))
    }
}

mod moments;
