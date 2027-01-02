//! What stands in for a feature that an interval has no value of.

use edgewit_forest::Fill;
use serde_json::{Value, json};

use crate::{Refusal, definition::Definition, feature::Feature, fields::Fields, row::Row};

const PART: &str = "imputation_option";

/// The values of a row, and what stands in for those that are missing.
pub(crate) struct Filled {
    /// `NaN` where there is none.
    pub given: Vec<f64>,
    pub values: Vec<f64>,
    pub missing: Vec<bool>,
}

impl Filled {
    /// Those of `row`, where `last` are the values before it. `None` when nothing stands in for what is missing.
    pub fn of(detector: &Definition, row: &Row, last: &[f64]) -> Option<Self> {
        let given = if row.values.is_empty() {
            vec![f64::NAN; last.len()]
        } else {
            row.values.clone()
        };
        let missing: Vec<bool> = given.iter().map(|value| !value.is_finite()).collect();
        if detector.imputation.is_none() && missing.contains(&true) {
            return None;
        }
        let instead = match &detector.imputation {
            Some(Imputation::Previous) | None => last.to_vec(),
            Some(fill) => fill.values(&detector.enabled()),
        };
        let values = given.iter().zip(&instead);
        let values =
            values.map(|(value, instead)| if value.is_finite() { *value } else { *instead });
        Some(Self {
            values: values.collect(),
            given,
            missing,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Imputation {
    Zero,
    Previous,
    /// By the names of the features.
    Fixed(Vec<(String, f64)>),
}

impl Imputation {
    pub(crate) fn parse(value: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of(value, PART)?;
        let method = fields.text("method")?.unwrap_or_default().to_uppercase();
        match method.as_str() {
            "ZERO" => Ok(Self::Zero),
            "PREVIOUS" => Ok(Self::Previous),
            "FIXED_VALUES" => {
                let values = fields
                    .list("default_fill")?
                    .into_iter()
                    .flatten()
                    .map(|fill| {
                        let fill = Fields::of(fill, "default_fill")?;
                        let name = fill.text("feature_name")?.unwrap_or_default();
                        let data = fill.get("data").and_then(Value::as_f64);
                        let data = data.ok_or_else(|| Refusal::bad("[data] must be a number"))?;
                        Ok((name, data))
                    });
                Ok(Self::Fixed(values.collect::<Result<_, _>>()?))
            }
            _ => Err(Refusal::bad(format!(
                "No enum constant org.opensearch.timeseries.dataprocessor.ImputationMethod.{method}"
            ))),
        }
    }

    pub(crate) fn check(&self, features: &[&Feature]) -> Result<(), Refusal> {
        let Self::Fixed(values) = self else {
            return Ok(());
        };
        let issue = |reason: String| Err(Refusal::issue(PART, reason));
        if values.is_empty() {
            return issue(
                "Enabled features are present, but no default fill values are provided.".into(),
            );
        }
        if values.len() != features.len() {
            return issue(format!(
                "Mismatch between the number of enabled features and default fill values. Number of default fill \
                 values: {}. Number of enabled features: {}.",
                values.len(),
                features.len()
            ));
        }
        let is_there = |feature: &&&Feature| values.iter().any(|(name, _)| *name == feature.name);
        match features.iter().find(|feature| !is_there(feature)) {
            Some(feature) => issue(format!("Missing feature name: {}.", feature.name)),
            None => Ok(()),
        }
    }

    /// For the enabled `features`, by their order; those of [`Imputation::Previous`] are 0.
    #[must_use]
    pub fn values(&self, features: &[&Feature]) -> Vec<f64> {
        let Self::Fixed(values) = self else {
            return vec![0.0; features.len()];
        };
        let value = |feature: &&Feature| {
            let value = values.iter().find(|(name, _)| *name == feature.name);
            value.map_or(0.0, |(_, value)| *value)
        };
        features.iter().map(value).collect()
    }

    /// What the forest puts in for them.
    #[must_use]
    pub fn fill(&self, features: &[&Feature]) -> Fill {
        match self {
            Self::Previous => Fill::Previous,
            Self::Zero | Self::Fixed(_) => Fill::Values(self.values(features)),
        }
    }

    #[must_use]
    pub fn render(&self) -> Value {
        match self {
            Self::Zero => json!({"method": "ZERO"}),
            Self::Previous => json!({"method": "PREVIOUS"}),
            Self::Fixed(values) => {
                let values = values
                    .iter()
                    .map(|(name, data)| json!({"feature_name": name, "data": data}));
                json!({"method": "FIXED_VALUES", "default_fill": values.collect::<Vec<_>>()})
            }
        }
    }
}

#[cfg(test)]
mod tests;
