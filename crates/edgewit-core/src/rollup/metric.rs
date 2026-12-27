//! What a rollup job keeps of a field for every group of documents.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::invalid;
use crate::{
    error::IndexError,
    json_tree::Node,
    search::{
        given::{list, mistaken, object},
        params::text,
    },
};

/// The metrics a job keeps for one source field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricField {
    pub source_field: String,
    pub metrics: Vec<Metric>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Min,
    Max,
    Sum,
    Avg,
    ValueCount,
}

impl Metric {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Min => "min",
            Self::Max => "max",
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::ValueCount => "value_count",
        }
    }

    /// Its name in OpenSearch's messages.
    fn class(self) -> &'static str {
        match self {
            Self::Min => "Min()",
            Self::Max => "Max()",
            Self::Sum => "Sum()",
            Self::Avg => "Average()",
            Self::ValueCount => "ValueCount()",
        }
    }

    pub(super) fn named(name: &str) -> Option<Self> {
        let all = [Self::Min, Self::Max, Self::Sum, Self::Avg, Self::ValueCount];
        all.into_iter().find(|metric| metric.name() == name)
    }

    /// Reads one of the `metrics` of a field: the last one it has.
    fn read(node: &Node) -> Result<Self, IndexError> {
        let mut metric = None;
        for field in object(node)? {
            let name = field.name.as_str();
            if name == "cardinality" {
                return Err(invalid(
                    "Edgewit does not support the metric [cardinality] in a rollup job",
                ));
            }
            let named = Self::named(name)
                .ok_or_else(|| invalid(format!("Invalid metric type [{name}] found in metrics")))?;
            if let Some(inner) = object(&field.value)?.first() {
                return Err(mistaken("END_OBJECT", "FIELD_NAME", inner.pos));
            }
            metric = Some(named);
        }
        metric.ok_or_else(|| invalid("Metric is null"))
    }
}

impl MetricField {
    /// Reads one of the `metrics` of a job.
    pub(super) fn read(node: &Node) -> Result<Self, IndexError> {
        let (mut source, mut target, mut metrics) = (None, None, Vec::new());
        for field in object(node)? {
            match field.name.as_str() {
                "source_field" => source = Some(text(&field.value)?),
                // As in OpenSearch, it is read and then forgotten.
                "target_field" => target = Some(text(&field.value)?),
                "metrics" => {
                    for metric in list(&field.value)? {
                        metrics.push(Metric::read(metric)?);
                    }
                }
                other => {
                    let why = format!("Invalid dimension type [{other}] found in rollup metrics");
                    return Err(invalid(why));
                }
            }
        }
        let source_field = source.ok_or_else(|| invalid("Source field must not be null"))?;
        if source_field.is_empty() || target.as_deref() == Some("") {
            return Err(invalid("Source and target field must not be empty"));
        }
        if metrics.is_empty() {
            return Err(invalid(format!(
                "Must specify at least one metric to aggregate on for {source_field}"
            )));
        }
        let is_twice = |(at, metric): (usize, &Metric)| metrics[..at].contains(metric);
        if metrics.iter().enumerate().any(is_twice) {
            let classes: Vec<&str> = metrics.iter().map(|metric| metric.class()).collect();
            return Err(invalid(format!(
                "Cannot have multiple metrics of the same type in a single rollup metric [[{}]]",
                classes.join(", ")
            )));
        }
        Ok(Self {
            source_field,
            metrics,
        })
    }

    pub(super) fn render(&self) -> Value {
        let metrics = self
            .metrics
            .iter()
            .map(|metric| json!({ metric.name(): {} }));
        json!({"source_field": self.source_field, "metrics": metrics.collect::<Vec<_>>()})
    }
}
