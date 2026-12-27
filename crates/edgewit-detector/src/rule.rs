//! Which anomalies do not matter: those that are too small, or on the side that nobody minds.

use edgewit_forest::Ignored;
use serde_json::{Value, json};

use crate::{Refusal, feature::Feature, fields::Fields};

const PART: &str = "rules";

/// By how much of the value one may be off without a rule that says otherwise.
const RATIO: f64 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    AboveBy,
    BelowBy,
    AboveByRatio,
    BelowByRatio,
    Above,
    Below,
}

/// The kinds with their names in a request.
const KINDS: [(Kind, &str); 6] = [
    (Kind::AboveBy, "ACTUAL_OVER_EXPECTED_MARGIN"),
    (Kind::BelowBy, "EXPECTED_OVER_ACTUAL_MARGIN"),
    (Kind::AboveByRatio, "ACTUAL_OVER_EXPECTED_RATIO"),
    (Kind::BelowByRatio, "EXPECTED_OVER_ACTUAL_RATIO"),
    (Kind::Above, "ACTUAL_IS_OVER_EXPECTED"),
    (Kind::Below, "ACTUAL_IS_BELOW_EXPECTED"),
];

impl Kind {
    fn parse(name: &str) -> Result<Self, Refusal> {
        let name = name.to_uppercase();
        let kind = KINDS.iter().find(|(_, known)| *known == name);
        kind.map(|(kind, _)| *kind)
            .ok_or_else(|| unknown("ThresholdType", &name))
    }

    fn name(self) -> &'static str {
        let kind = KINDS.iter().find(|(kind, _)| *kind == self);
        kind.map_or("", |(_, name)| name)
    }

    /// Whether it says how far a value may be off.
    const fn has_value(self) -> bool {
        !matches!(self, Self::Above | Self::Below)
    }
}

/// An anomaly is ignored when this holds for one of its features.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    pub feature: String,
    pub kind: Kind,
    /// As it was written: `LTE` is the only one there is.
    operator: Option<String>,
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub conditions: Vec<Condition>,
}

impl Condition {
    fn parse(value: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of(value, "conditions")?;
        let kind = fields.text("threshold_type")?;
        let operator = fields
            .text("operator")?
            .map(|operator| operator.to_uppercase());
        if let Some(operator) = operator.as_deref().filter(|operator| *operator != "LTE") {
            return Err(unknown("Operator", operator));
        }
        let feature = fields.text("feature_name")?;
        Ok(Self {
            feature: feature.ok_or_else(|| wrong("A condition is missing the feature name."))?,
            kind: Kind::parse(&kind.unwrap_or_default())?,
            operator,
            value: fields.get("value").and_then(Value::as_f64),
        })
    }

    fn check(&self, features: &[Feature]) -> Result<(), Refusal> {
        let name = &self.feature;
        let Some(feature) = features.iter().find(|feature| feature.name == *name) else {
            let reason =
                format!("Feature \"{name}\" specified in a suppression rule does not exist.");
            return Err(wrong(&reason));
        };
        if !feature.enabled {
            let reason =
                format!("Feature \"{name}\" specified in a suppression rule is not enabled.");
            return Err(wrong(&reason));
        }
        match self.value {
            _ if !self.kind.has_value() && (self.value.is_some() || self.operator.is_some()) => {
                Err(wrong(&format!(
                    "For threshold type \"{}\", both operator and value must be empty or null, as this rule compares \
                     actual to expected values directly",
                    self.kind.name()
                )))
            }
            None if self.kind.has_value() => {
                let reason =
                    format!("The threshold value for feature \"{name}\" is not a valid number.");
                Err(wrong(&reason))
            }
            Some(value) if value <= 0.0 => {
                let reason = format!(
                    "The threshold value for feature \"{name}\" must be a positive number."
                );
                Err(wrong(&reason))
            }
            _ => Ok(()),
        }
    }

    fn render(&self) -> Value {
        let mut shown = json!({
            "feature_name": self.feature,
            "threshold_type": self.kind.name(),
            "operator": self.operator,
        });
        if let Some(value) = self.value {
            shown["value"] = json!(value);
        }
        shown
    }
}

impl Rule {
    fn parse(value: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of(value, PART)?;
        let action = fields.text("action")?.unwrap_or_default().to_uppercase();
        if action != "IGNORE_ANOMALY" {
            return Err(unknown("Action", &action));
        }
        let conditions = fields.list("conditions")?;
        let conditions = conditions.ok_or_else(|| {
            wrong("A suppression rule or its conditions are not properly defined.")
        })?;
        let conditions = conditions.iter().map(Condition::parse);
        Ok(Self {
            conditions: conditions.collect::<Result<_, _>>()?,
        })
    }

    /// Those in `value`, for `features`. Without any, a value may be off by a fifth.
    pub(crate) fn all(
        value: Option<&Vec<Value>>,
        features: &[Feature],
    ) -> Result<Vec<Self>, Refusal> {
        let rules = value.into_iter().flatten().map(Self::parse);
        let rules: Vec<Self> = rules.collect::<Result<_, _>>()?;
        if rules.is_empty() {
            let enabled = features.iter().filter(|feature| feature.enabled);
            return Ok(enabled.map(Self::usual).collect());
        }
        if features.is_empty() {
            return Err(wrong(
                "Features are not defined while suppression rules are provided.",
            ));
        }
        for condition in rules.iter().flat_map(|rule| &rule.conditions) {
            condition.check(features)?;
        }
        Ok(rules)
    }

    fn usual(feature: &Feature) -> Self {
        let condition = |kind| Condition {
            feature: feature.name.clone(),
            kind,
            operator: Some("LTE".into()),
            value: Some(RATIO),
        };
        Self {
            conditions: vec![condition(Kind::AboveByRatio), condition(Kind::BelowByRatio)],
        }
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let conditions: Vec<Value> = self.conditions.iter().map(Condition::render).collect();
        json!({"action": "IGNORE_ANOMALY", "conditions": conditions})
    }
}

/// What the `rules` say of the enabled `features`, by their order.
#[must_use]
pub fn ignored(rules: &[Rule], features: &[&Feature]) -> Ignored {
    let mut ignored = Ignored::none(features.len());
    for condition in rules.iter().flat_map(|rule| &rule.conditions) {
        let at = features
            .iter()
            .position(|feature| feature.name == condition.feature);
        let (Some(at), Some(value)) = (at, condition.value) else {
            continue;
        };
        match condition.kind {
            Kind::AboveBy => ignored.above[at] = value,
            Kind::BelowBy => ignored.below[at] = value,
            Kind::AboveByRatio => ignored.above_ratio[at] = value,
            Kind::BelowByRatio => ignored.below_ratio[at] = value,
            Kind::Above | Kind::Below => {}
        }
    }
    ignored
}

fn wrong(reason: &str) -> Refusal {
    Refusal::issue(PART, format!("Suppression Rule Error: {reason}"))
}

fn unknown(what: &str, name: &str) -> Refusal {
    Refusal::bad(format!(
        "No enum constant org.opensearch.ad.model.{what}.{name}"
    ))
}

#[cfg(test)]
mod tests;
