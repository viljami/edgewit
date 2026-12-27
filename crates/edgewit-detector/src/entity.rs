//! One of the things that a detector with categories watches: its value in each category.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Refusal;

/// The categories with their values, in the order of the detector.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Entity(pub Vec<(String, String)>);

impl Entity {
    /// That of a bucket with this `key`.
    #[must_use]
    pub fn of_key(categories: &[String], key: &Value) -> Self {
        let values = categories.iter().map(|category| {
            let value = match &key[category] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            (category.clone(), value)
        });
        Self(values.collect())
    }

    /// That in a request: `[{"name": …, "value": …}]`, or an object with the names.
    ///
    /// # Errors
    ///
    /// It is something else, or not one of a detector with these `categories`.
    pub fn parse(categories: &[String], value: &Value) -> Result<Self, Refusal> {
        let find = |category: &String| {
            let listed = value.as_array().into_iter().flatten();
            let listed = listed.filter(|entry| entry["name"] == category.as_str());
            let found = listed
                .map(|entry| &entry["value"])
                .chain(value.get(category))
                .find_map(Value::as_str);
            found.map(|found| (category.clone(), found.to_owned()))
        };
        let values: Option<Vec<_>> = categories.iter().map(find).collect();
        let values = values.filter(|values| !values.is_empty());
        values.map(Self).ok_or_else(|| {
            Refusal::bad("Please specify a value for each category field of the entity")
        })
    }

    /// The clauses that find its documents.
    pub fn terms(&self) -> impl Iterator<Item = Value> + '_ {
        self.0
            .iter()
            .map(|(name, value)| json!({"term": {(name): {"value": value}}}))
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let values = self
            .0
            .iter()
            .map(|(name, value)| json!({"name": name, "value": value}));
        values.collect()
    }
}

#[cfg(test)]
mod tests;
