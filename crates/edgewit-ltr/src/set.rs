//! A set of features, in the order in which a model takes their scores.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{
    Refusal,
    feature::{Feature, resolve},
    fields::Fields,
};

/// What the type of a set is called.
pub const TYPE: &str = "featureset";

/// How many features a set has at most.
pub const MOST: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct FeatureSet {
    pub name: String,
    pub features: Vec<Feature>,
}

impl FeatureSet {
    /// Reads `body`. Without a name there, it is `name`.
    ///
    /// # Errors
    ///
    /// A field is unknown or not what it should be, or two features have the same name.
    pub fn parse(body: &Value, name: Option<&str>) -> Result<Self, Refusal> {
        let fields = Fields::of(TYPE, body, &["name", "features"])?;
        let name = resolve(&fields, name)?;
        let features = fields.values("features")?.unwrap_or_default();
        let features = features.iter().map(|feature| Feature::parse(feature, None));
        Self::new(name, features.collect::<Result<_, _>>()?)
    }

    fn new(name: String, features: Vec<Feature>) -> Result<Self, Refusal> {
        let set = Self { name, features };
        if set.features.len() > MOST {
            return Err(Refusal::bad("The resulting feature set would be too large"));
        }
        let places = set.places();
        if places.len() < set.features.len() {
            let is_twice = |(at, feature): &(usize, &Feature)| places[feature.name.as_str()] != *at;
            let twice = set.features.iter().enumerate().find(is_twice);
            return Err(Refusal::bad(format!(
                "Feature [{}] defined twice in this set: feature names must be unique in a set.",
                twice.map_or("", |(_, feature)| feature.name.as_str())
            )));
        }
        Ok(set)
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let features: Vec<Value> = self.features.iter().map(Feature::render).collect();
        json!({"name": self.name, "features": features})
    }

    /// Where each feature is in the set.
    #[must_use]
    pub fn places(&self) -> HashMap<&str, usize> {
        let names = self.features.iter().map(|feature| feature.name.as_str());
        names.enumerate().map(|(at, name)| (name, at)).collect()
    }

    /// The set with `more` features. With `merge` they take the places of those with the same names.
    ///
    /// # Errors
    ///
    /// There are too many, or two with the same name.
    pub fn with(self, more: Vec<Feature>, merge: bool) -> Result<Self, Refusal> {
        let places: HashMap<String, usize> = if merge {
            let places = self.places().into_iter();
            places.map(|(name, at)| (name.to_owned(), at)).collect()
        } else {
            HashMap::new()
        };
        let mut features = self.features;
        for feature in more {
            match places.get(&feature.name) {
                Some(at) => features[*at] = feature,
                None => features.push(feature),
            }
        }
        Self::new(self.name, features)
    }

    /// Checks that Edgewit knows the languages of the features, and that the derived ones are made of others.
    ///
    /// # Errors
    ///
    /// Says what is wrong with the first one that cannot be used.
    pub fn check(&self) -> Result<(), Refusal> {
        let places = self.places();
        for feature in &self.features {
            let Some(expression) = feature.expression()? else {
                continue;
            };
            for name in expression.names() {
                let is_param = feature.params.contains(name);
                match (places.contains_key(name.as_str()), is_param) {
                    (false, false) => {
                        return Err(Refusal::bad(format!(
                            "Derived feature [{}] refers to unknown feature or parameter: [{name}]",
                            feature.name
                        )));
                    }
                    (true, true) => {
                        return Err(Refusal::bad(format!(
                            "Duplicate name {name} . Cannot be used as both feature name and query parameter name"
                        )));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
