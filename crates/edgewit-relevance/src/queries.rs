//! The queries of a query set: what people search for.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::text::{check_key, check_value};

/// One query: its text, and what else a query template can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub custom: BTreeMap<String, String>,
}

/// A value as the text that Java makes of it.
fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

impl Entry {
    /// A query that is only a text.
    #[must_use]
    pub fn of(text: String) -> Self {
        Self {
            text,
            custom: BTreeMap::new(),
        }
    }

    /// A query as a request has it: `queryText`, and any other fields.
    ///
    /// # Errors
    ///
    /// Why it cannot be used, in OpenSearch's words.
    pub fn parse(query: &Map<String, Value>) -> Result<Self, String> {
        let query_text = query.get("queryText").filter(|text| !text.is_null());
        let query_text = text(query_text.ok_or("queryText is required")?);
        check_value(&query_text).map_err(|why| format!("Invalid queryText: {why}"))?;
        let mut custom = BTreeMap::new();
        for (key, value) in query {
            if key == "queryText" || value.is_null() {
                continue;
            }
            let value = text(value);
            check_key(key).map_err(|why| format!("Invalid field name '{key}': {why}"))?;
            // OpenSearch keeps an empty field, though a query needs a text.
            if !value.is_empty() {
                check_value(&value)
                    .map_err(|why| format!("Invalid value for field '{key}': {why}"))?;
            }
            custom.insert(key.clone(), value);
        }
        Ok(Self {
            text: query_text,
            custom,
        })
    }

    /// The query as the document of the query set has it.
    #[must_use]
    pub fn stored(&self) -> Value {
        json!({"queryText": self.text, "customFields": self.custom})
    }

    /// The query as a judgment by a language model names it: its text, and its other fields after a `#`.
    #[must_use]
    pub fn key(&self) -> String {
        if self.custom.is_empty() {
            return self.text.clone();
        }
        format!("{}#{}", self.text, json!(self.custom))
    }

    /// The query that a judgment names. Without fields after the first `#` it is all text.
    #[must_use]
    pub fn of_key(key: &str) -> Self {
        let parts = key.split_once('#');
        let custom = parts.and_then(|(_, custom)| serde_json::from_str(custom).ok());
        let (Some((query, _)), Some(Value::Object(custom))) = (parts, custom) else {
            return Self::of(key.to_owned());
        };
        let custom = custom.iter().filter(|(_, value)| !value.is_null());
        Self {
            text: query.to_owned(),
            custom: custom
                .map(|(key, value)| (key.clone(), text(value)))
                .collect(),
        }
    }

    /// The queries of the document of a query set.
    #[must_use]
    pub fn all(set: &Value) -> Vec<Self> {
        let queries = set["querySetQueries"].as_array().into_iter().flatten();
        queries
            .filter_map(|query| {
                let custom = query["customFields"].as_object().into_iter().flatten();
                Some(Self {
                    text: query["queryText"].as_str()?.to_owned(),
                    custom: custom
                        .map(|(key, value)| (key.clone(), text(value)))
                        .collect(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
