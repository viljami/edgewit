//! `weighted_avg`: a mean in which each document's values count by its weight, another field.
//! <https://docs.opensearch.org/3.10/aggregations/metric/weighted-avg/>

use serde_json::{Map, Value};

use super::{
    body::{invalid_at, invalid_in, mistyped, text, unknown},
    decimal::Decimal,
    kahan::Kahan,
    render::measured,
    request::{Agg, AggKind, Metric, Source},
    state::State,
    value_type::ValueType,
    values::Val,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
};

/// The aggregation and where it reads its values. The weights are read by an aggregation inside it, which the request
/// cannot name and the response does not show ([`weight`]).
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or malformed parameter, and its
/// `illegal_argument_exception` without a value or a weight.
pub(super) fn parse(node: &Node) -> Result<(AggKind, Source), IndexError> {
    let name = "weighted_avg";
    let mut value = None;
    let mut weight = None;
    let mut format = None;
    for field in node.fields().unwrap_or_default() {
        match field.name.as_str() {
            "value" => value = Some(source(field)?),
            "weight" => weight = Some(source(field)?),
            "format" => format = Some(text(name, field)?),
            // It says how to read a script's values.
            "value_type" => {
                if ValueType::parse(name, field)?.is_text() {
                    let given = field.value.as_str().unwrap_or_default();
                    let why = format!(
                        "Aggregation [{name}] was configured with an incompatible value type [{given}].  It can only \
                         work on value off type [numeric]"
                    );
                    return Err(invalid_at(name, field, field.value.pos, why));
                }
            }
            _ => return Err(unknown(name, field)),
        }
    }
    let missing = |what: &str| {
        IndexError::illegal_argument(format!(
            "Could not find field name [{what}] in multiValuesSource"
        ))
    };
    let mut value = value.ok_or_else(|| missing("value"))?;
    value.format = format;
    let weight = weight.ok_or_else(|| missing("weight"))?;
    Ok((AggKind::WeightedAvg(Box::new(weight)), value))
}

/// The `field` and `missing` of `value` or `weight`.
fn source(field: &Field) -> Result<Source, IndexError> {
    let agg = "weighted_avg";
    let Kind::Object(parts) = &field.value.kind else {
        return Err(mistyped(agg, field));
    };
    let mut source = Source::default();
    for part in parts {
        match part.name.as_str() {
            "field" => source.field = Some(text("field_config", part)?),
            "missing" => source.missing = Some(part.value.to_value()),
            "script" => {
                return Err(IndexError::illegal_argument(
                    "[script] in [weighted_avg] is not supported by Edgewit",
                ));
            }
            _ => return Err(invalid_in(agg, field, part, unknown("field_config", part))),
        }
    }
    if source.field.is_none() {
        let cause = IndexError::illegal_argument(
            "[field] and [script] cannot both be null.  Please specify one or the other.",
        );
        return Err(IndexError::x_content(
            field.value.end,
            agg,
            &format!("failed to parse field [{}]", field.name),
            Some(cause),
        ));
    }
    Ok(source)
}

/// The aggregation inside a `weighted_avg` that reads the weights from `source`.
pub(super) fn weight(source: &Source) -> Agg {
    Agg {
        name: "weight".to_owned(),
        kind: AggKind::Metric(Metric::Sum),
        source: source.clone(),
        subs: Vec::new(),
        meta: None,
    }
}

/// The weighted values seen so far.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Weighted {
    values: Kahan,
    weights: Kahan,
    /// Whether a document had several weights, which fails the search.
    is_ambiguous: bool,
}

impl Weighted {
    /// Adds a document's `values`, unless it has no weight.
    pub fn add(&mut self, values: &[Val], weights: &[Val]) {
        let mut weights = weights.iter().filter_map(Val::number);
        let Some(weight) = weights.next() else {
            return;
        };
        for value in values.iter().filter_map(Val::number) {
            self.is_ambiguous |= weights.next().is_some();
            self.values.add(value * weight);
            self.weights.add(weight);
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.values.add(other.values.value);
        self.weights.add(other.weights.value);
        self.is_ambiguous |= other.is_ambiguous;
    }

    /// The mean; `NaN` without a weight.
    #[must_use]
    pub fn mean(&self) -> f64 {
        if self.weights.value == 0.0 {
            f64::NAN
        } else {
            self.values.value / self.weights.value
        }
    }

    #[must_use]
    pub fn shown(&self, format: Option<&Decimal>) -> Value {
        let mean = self.mean();
        let mut out = Map::new();
        out.insert(
            "value".into(),
            if mean.is_nan() {
                Value::Null
            } else {
                measured(mean)
            },
        );
        if let Some(format) = format.filter(|_| !mean.is_nan()) {
            out.insert("value_as_string".into(), format.show(mean).into());
        }
        Value::Object(out)
    }
}

/// Refuses the results `states` of a shard when a document had several weights.
///
/// # Errors
///
/// OpenSearch's `aggregation_execution_exception`.
pub fn check(aggs: &[Agg], states: &[State]) -> Result<(), IndexError> {
    for (agg, state) in aggs.iter().zip(states) {
        match state {
            State::Weighted(weighted) if weighted.is_ambiguous => {
                return Err(IndexError::of(
                    ErrorKind::AggregationExecutionException,
                    "Encountered more than one weight for a single document. Use a script to combine multiple \
                     weights-per-doc into a single value.",
                ));
            }
            state if has_weights(&agg.subs) => {
                for bucket in state.buckets() {
                    check(&agg.subs, &bucket.subs)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn has_weights(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| matches!(agg.kind, AggKind::WeightedAvg(_)) || has_weights(&agg.subs))
}

#[cfg(test)]
mod tests;
