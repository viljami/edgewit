//! What requests about sets of features ask for: more features in one, or a model with one.

use serde_json::Value;

use crate::{
    Refusal,
    element::Validation,
    feature::Feature,
    fields::{Fields, WRONG},
    model::Definition,
};

/// The features to add to a set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Added {
    pub features: Vec<Feature>,
    pub validation: Option<Validation>,
}

impl Added {
    /// Reads `body`.
    ///
    /// # Errors
    ///
    /// A field is unknown or not what it should be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of("features", body, &["features", "validation"])?;
        let features = fields.values("features")?.unwrap_or_default();
        let features = features.iter().map(|feature| Feature::parse(feature, None));
        Ok(Self {
            features: features.collect::<Result<_, _>>()?,
            validation: validation("features", &fields)?,
        })
    }
}

/// The model to make with a set.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub name: String,
    pub model: Definition,
    pub validation: Option<Validation>,
}

impl Made {
    /// Reads `body`.
    ///
    /// # Errors
    ///
    /// A field is missing, unknown or not what it should be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of("create_model_from_set", body, &["model", "validation"])?;
        let missing = |name: &str| Refusal::parsing(format!("Missing required value [{name}]"));
        let model = fields.get("model").ok_or_else(|| missing("model"))?;
        let model = Fields::of("model", model, &["name", "model"])?;
        Ok(Self {
            name: model.text("name")?.ok_or_else(|| missing("name"))?,
            model: Definition::parse(model.get("model").ok_or_else(|| missing("model"))?)?,
            validation: validation("create_model_from_set", &fields)?,
        })
    }
}

/// How to try what is in `fields`, those of the object `parser`.
pub(crate) fn validation(parser: &str, fields: &Fields) -> Result<Option<Validation>, Refusal> {
    let body = fields.get("validation");
    let read = body.map(Validation::parse).transpose();
    read.map_err(|refusal| {
        let reason = format!("[{parser}] failed to parse field [validation]");
        refusal.within(WRONG, reason)
    })
}

#[cfg(test)]
mod tests;
