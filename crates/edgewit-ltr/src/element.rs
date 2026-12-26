//! What a store of features keeps: features, sets of them, and models.

use serde_json::{Value, json};

use crate::{
    Refusal,
    asked::validation,
    feature::{self, Feature},
    fields::Fields,
    model::{self, Model},
    set::{self, FeatureSet},
};

/// The types of elements, in the order in which OpenSearch lists them.
pub const TYPES: [&str; 3] = [feature::TYPE, set::TYPE, model::TYPE];

#[derive(Debug, Clone, PartialEq)]
pub enum Element {
    Feature(Feature),
    Set(FeatureSet),
    Model(Box<Model>),
}

/// The index and the parameters that an element is tried with before it is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Validation {
    pub index: String,
    pub params: Value,
}

impl Validation {
    /// Reads `body`.
    ///
    /// # Errors
    ///
    /// The index or the parameters are missing.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of("feature_validation", body, &["index", "params"])?;
        let params = fields.get("params").filter(|params| params.is_object());
        match (fields.text("index")?, params) {
            (Some(index), Some(params)) => Ok(Self {
                index,
                params: params.clone(),
            }),
            (index, _) => {
                let missing = if index.is_none() { "index" } else { "params" };
                Err(Refusal::bad(format!("Required [{missing}]")))
            }
        }
    }
}

impl Element {
    /// Reads the element `name` from `body`, which may say how to validate it.
    ///
    /// # Errors
    ///
    /// There is no element, more than one, or one that cannot be read.
    pub fn parse(body: &Value, name: &str) -> Result<(Self, Option<Validation>), Refusal> {
        let known = [feature::TYPE, set::TYPE, model::TYPE, "validation"];
        let fields = Fields::of("storable_elements", body, &known)?;
        let mut found = None;
        for kind in TYPES {
            let Some(body) = fields.get(kind) else {
                continue;
            };
            if found.is_some() {
                return Err(Refusal::bad(format!(
                    "[{kind}] already set, only one element can be set at a time ({}).",
                    TYPES.join(",")
                )));
            }
            let element = Self::read(kind, body, Some(name));
            let element = element.map_err(|refusal| refusal.in_field("storable_elements", kind));
            found = Some(element?);
        }
        let element = found.ok_or_else(|| {
            let types = TYPES.join(",");
            Refusal::parsing(format!("Element of type [{types}] is mandatory."))
        })?;
        Ok((element, validation("storable_elements", &fields)?))
    }

    fn read(kind: &str, body: &Value, name: Option<&str>) -> Result<Self, Refusal> {
        Ok(match kind {
            feature::TYPE => Self::Feature(Feature::parse(body, name)?),
            set::TYPE => Self::Set(FeatureSet::parse(body, name)?),
            _ => Self::Model(Box::new(Model::parse(body, name)?)),
        })
    }

    /// The element of the type `kind` in `source`, a document of a store.
    ///
    /// # Errors
    ///
    /// There is none, or one that cannot be read.
    pub fn stored(source: &Value, kind: &str) -> Result<Self, Refusal> {
        let Some(body) = source.get(kind) else {
            return Err(Refusal::bad("No StorableElement found."));
        };
        Self::read(kind, body, None)
    }

    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Feature(_) => feature::TYPE,
            Self::Set(_) => set::TYPE,
            Self::Model(_) => model::TYPE,
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Feature(feature) => &feature.name,
            Self::Set(set) => &set.name,
            Self::Model(model) => &model.name,
        }
    }

    /// The document of a store that keeps it.
    #[must_use]
    pub fn source(&self) -> Value {
        let body = match self {
            Self::Feature(feature) => feature.render(),
            Self::Set(set) => set.render(),
            Self::Model(model) => model.render(),
        };
        json!({"name": self.name(), "type": self.kind(), self.kind(): body})
    }

    /// Checks that it can be used in a search.
    ///
    /// # Errors
    ///
    /// Says what is wrong with it.
    pub fn check(&self) -> Result<(), Refusal> {
        match self {
            Self::Feature(feature) => feature.expression().map(|_| ()),
            Self::Set(set) => set.check(),
            Self::Model(model) => model.ranker().map(|_| ()),
        }
    }
}

/// The id of the document that keeps the element `name` of the type `kind`.
#[must_use]
pub fn id(kind: &str, name: &str) -> String {
    format!("{kind}-{name}")
}

#[cfg(test)]
mod tests;
