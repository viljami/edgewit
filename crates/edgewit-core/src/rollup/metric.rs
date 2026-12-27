//! What a rollup job keeps of a field for every group of documents.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::invalid;
use crate::{
    aggs::distinct::DEFAULT_THRESHOLD,
    error::IndexError,
    json_tree::{self, Field, Node},
    search::{
        given::{list, long, mistaken, object},
        params::text,
    },
};

pub(super) const THRESHOLD: &str = "precision_threshold";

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
    /// The sketch of the values (ADR 0394).
    Cardinality {
        precision_threshold: u64,
    },
}

impl Metric {
    /// Each metric, without parameters.
    pub(super) const ALL: [Self; 6] = [
        Self::Min,
        Self::Max,
        Self::Sum,
        Self::Avg,
        Self::ValueCount,
        Self::Cardinality {
            precision_threshold: DEFAULT_THRESHOLD,
        },
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Min => "min",
            Self::Max => "max",
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::ValueCount => "value_count",
            Self::Cardinality { .. } => "cardinality",
        }
    }

    /// Its name in OpenSearch's messages.
    fn class(self) -> String {
        match self {
            Self::Min => "Min()".to_owned(),
            Self::Max => "Max()".to_owned(),
            Self::Sum => "Sum()".to_owned(),
            Self::Avg => "Average()".to_owned(),
            Self::ValueCount => "ValueCount()".to_owned(),
            Self::Cardinality {
                precision_threshold,
            } => format!("Cardinality(precisionThreshold={precision_threshold})"),
        }
    }

    /// The metric `name` without parameters.
    pub(super) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|metric| metric.name() == name)
    }

    /// Reads one of the `metrics` of a field: the last one it has.
    fn read(node: &Node) -> Result<Self, IndexError> {
        let mut metric = None;
        for field in object(node)? {
            let name = field.name.as_str();
            let named = Self::named(name)
                .ok_or_else(|| invalid(format!("Invalid metric type [{name}] found in metrics")))?;
            let inner = object(&field.value)?;
            metric = Some(match named {
                Self::Cardinality { .. } => Self::Cardinality {
                    precision_threshold: threshold(inner)?,
                },
                _ if let Some(inner) = inner.first() => {
                    return Err(mistaken("END_OBJECT", "FIELD_NAME", inner.pos));
                }
                named => named,
            });
        }
        metric.ok_or_else(|| invalid("Metric is null"))
    }

    fn render(self) -> Value {
        let params = match self {
            Self::Cardinality {
                precision_threshold,
            } if precision_threshold != DEFAULT_THRESHOLD => {
                json!({THRESHOLD: precision_threshold})
            }
            _ => json!({}),
        };
        json!({ self.name(): params })
    }
}

/// The `precision_threshold` among the parameters `given` of a `cardinality`.
fn threshold(given: &[Field]) -> Result<u64, IndexError> {
    let mut threshold = DEFAULT_THRESHOLD;
    for field in given {
        if field.name != THRESHOLD {
            return Err(invalid(format!(
                "Invalid field [{}] found in cardinality metric",
                field.name
            )));
        }
        let given = long(&field.value)?;
        let positive = u64::try_from(given).ok().filter(|given| *given > 0);
        threshold = positive.ok_or_else(|| {
            invalid(format!(
                "Precision threshold must be positive, got: {given}"
            ))
        })?;
    }
    Ok(threshold)
}

impl MetricField {
    /// Those that a job is shown with; none when they cannot be read.
    pub(super) fn all(shown: &Value) -> Option<Vec<Self>> {
        let node = json_tree::parse(&shown.to_string()).ok()?;
        list(&node)
            .ok()?
            .iter()
            .map(|field| Self::read(field).ok())
            .collect()
    }

    /// The `precision_threshold` of its `cardinality`, if it has one.
    pub(super) fn threshold(&self) -> Option<u64> {
        self.metrics.iter().find_map(|metric| match metric {
            Metric::Cardinality {
                precision_threshold,
            } => Some(*precision_threshold),
            _ => None,
        })
    }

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
        let is_twice = |(at, metric): (usize, &Metric)| {
            let mut before = metrics[..at].iter();
            before.any(|before| before.name() == metric.name())
        };
        if metrics.iter().enumerate().any(is_twice) {
            let classes: Vec<String> = metrics.iter().map(|metric| metric.class()).collect();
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
        let metrics = self.metrics.iter().map(|metric| metric.render());
        json!({"source_field": self.source_field, "metrics": metrics.collect::<Vec<_>>()})
    }
}
