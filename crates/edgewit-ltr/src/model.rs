//! A model: a set of features, and what turns their scores into one.

use serde_json::{Map, Value, json};

use crate::{
    Refusal, feature::resolve, fields::Fields, normalizer::Normalizer, ranker::Ranker,
    set::FeatureSet,
};

/// What the type of a model is called.
pub const TYPE: &str = "model";

/// How the scores of features are ranked, as it is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    /// What wrote the model, such as `model/ranklib`.
    pub kind: String,
    /// A text, or JSON.
    pub definition: Value,
    /// The features that are brought to another scale first.
    pub normalizers: Vec<(String, Normalizer)>,
}

impl Definition {
    /// Reads `body`.
    ///
    /// # Errors
    ///
    /// A field is missing, unknown or not what it should be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let known = ["type", "definition", "feature_normalizers"];
        let fields = Fields::of(TYPE, body, &known)?;
        let missing = |name: &str| Refusal::parsing(format!("Field [model.{name}] is mandatory"));
        let kind = fields.text("type")?.ok_or_else(|| missing("type"))?;
        let definition = match fields.get("definition") {
            Some(definition @ (Value::String(_) | Value::Object(_) | Value::Array(_))) => {
                definition.clone()
            }
            _ => return Err(missing("definition")),
        };
        let mut normalizers = Vec::new();
        if let Some(body) = fields.get("feature_normalizers") {
            let Value::Object(body) = body else {
                return Err(Refusal::parsing(
                    "[model] failed to parse field [feature_normalizers]",
                ));
            };
            for (name, body) in body {
                normalizers.push((name.clone(), Normalizer::parse(body)?));
            }
        }
        Ok(Self {
            kind,
            definition,
            normalizers,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let normalizers = self.normalizers.iter();
        let normalizers: Map<String, Value> = normalizers
            .map(|(name, normalizer)| (name.clone(), normalizer.render()))
            .collect();
        json!({"type": self.kind, "definition": self.definition, "feature_normalizers": normalizers})
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub name: String,
    pub set: FeatureSet,
    pub model: Definition,
}

impl Model {
    /// Reads `body`. Without a name there, it is `name`.
    ///
    /// # Errors
    ///
    /// A field is missing, unknown or not what it should be.
    pub fn parse(body: &Value, name: Option<&str>) -> Result<Self, Refusal> {
        let fields = Fields::of(TYPE, body, &["name", "feature_set", "model"])?;
        let missing = |name: &str| Refusal::parsing(format!("Field [{name}] is mandatory"));
        let set = fields.get("feature_set");
        let model = fields.get("model");
        Ok(Self {
            name: resolve(&fields, name)?,
            set: FeatureSet::parse(set.ok_or_else(|| missing("feature_set"))?, None)?,
            model: Definition::parse(model.ok_or_else(|| missing("model"))?)?,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        json!({"name": self.name, "feature_set": self.set.render(), "model": self.model.render()})
    }

    /// What ranks the scores of the features.
    ///
    /// # Errors
    ///
    /// The definition is not one of its type, or is about features that the set does not have.
    pub fn ranker(&self) -> Result<Ranker, Refusal> {
        self.set
            .check()
            .and_then(|()| Ranker::parse(&self.set, &self.model))
            .map_err(|refusal| {
                let reason = format!(
                    "Error while parsing model [{}] with type [{}]",
                    self.name, self.model.kind
                );
                refusal.within("illegal_argument_exception", reason)
            })
    }
}
