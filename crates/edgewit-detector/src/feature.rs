//! What a detector looks at: an aggregation over the documents of each interval.

use serde_json::{Map, Value, json};

use crate::{Refusal, fields::Fields};

const PART: &str = "feature_attributes";

/// The most features that a detector may have, as OpenSearch's setting `max_anomaly_features` has it.
pub const MOST: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    /// `None` for one that has none yet.
    pub id: Option<String>,
    pub name: String,
    pub enabled: bool,
    /// One aggregation with its name.
    pub aggregation: Map<String, Value>,
}

impl Feature {
    fn parse(value: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of(value, PART)?;
        let name = fields.text("feature_name")?;
        let name = name.filter(|name| !name.trim().is_empty());
        let name = name.ok_or_else(|| Refusal::bad("Feature name should be set"))?;
        let aggregation = match fields.get("aggregation_query") {
            None => Map::new(),
            Some(query) => Fields::of(query, "aggregation_query")?.0.clone(),
        };
        if aggregation.len() > 1 {
            let reason =
                format!("Custom query error: the feature [{name}] must have one aggregation");
            return Err(Refusal::issue(PART, reason));
        }
        Ok(Self {
            id: fields.text("feature_id")?,
            name,
            enabled: fields.flag("feature_enabled")?.unwrap_or(true),
            aggregation,
        })
    }

    /// Those in `value`.
    pub(crate) fn all(value: Option<&Vec<Value>>) -> Result<Vec<Self>, Refusal> {
        value.into_iter().flatten().map(Self::parse).collect()
    }

    pub(crate) fn check(features: &[Self]) -> Result<(), Refusal> {
        let issue = |reason: String| Err(Refusal::issue(PART, reason));
        let is_twice = |at: usize| {
            let is_same = |other: &Self| other.name == features[at].name;
            features[..at].iter().filter(|other| is_same(other)).count() == 1
        };
        let twice = (0..features.len()).filter(|at| is_twice(*at));
        let twice: Vec<&str> = twice.map(|at| features[at].name.as_str()).collect();
        if !twice.is_empty() {
            let names = twice.join(", ");
            return issue(format!(
                "[{names}] appears more than once. Feature name has to be unique"
            ));
        }
        if features.len() > MOST {
            return issue(format!("Can't create more than {MOST} feature(s)"));
        }
        Ok(())
    }

    /// The aggregation, without its name.
    #[must_use]
    pub fn query(&self) -> Value {
        self.aggregation
            .values()
            .next()
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "feature_id": self.id,
            "feature_name": self.name,
            "feature_enabled": self.enabled,
            "aggregation_query": self.aggregation,
        })
    }
}
