//! `_source` in mappings (ADR 0365): which fields requests see of a document's `_source`, or whether they see one at
//! all. <https://docs.opensearch.org/3.10/field-types/metadata-fields/source/>
//!
//! The index keeps every document whole all the same: its copies, `nested` queries and `_shrink` read it.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::Mappings;
use crate::{error::IndexError, search::source::SourceFilter};

/// The `_source` of the mappings of an index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub includes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excludes: Vec<String>,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            enabled: true,
            includes: Vec::new(),
            excludes: Vec::new(),
        }
    }
}

impl Shown {
    /// Parses the `_source` object of a mapping body.
    ///
    /// # Errors
    ///
    /// OpenSearch's errors for a value that is not an object, an unknown parameter or a value of another type.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let Value::Object(params) = value else {
            // OpenSearch's message names `_parent`, a metadata field it no longer has.
            return Err(IndexError::illegal_argument(
                "[_parent] must be an object containing [type]",
            ));
        };
        let mut shown = Self::default();
        for (param, value) in params {
            match param.as_str() {
                "enabled" | "includes" | "excludes" if value.is_null() => {
                    return Err(IndexError::mapper_parsing(format!(
                        "[{param}] on mapper [_source] of type [null] must not have a [null] value"
                    )));
                }
                "enabled" => shown.enabled = super::routing::flag(value)?,
                "includes" => shown.includes = patterns(value)?,
                "excludes" => shown.excludes = patterns(value)?,
                "recovery_source_enabled" | "recovery_source_excludes" => {
                    return Err(IndexError::mapper_parsing(format!(
                        "Edgewit does not support [{param}] of [_source]: it always keeps the whole document for recovery"
                    )));
                }
                _ => {
                    return Err(IndexError::mapper_parsing(format!(
                        "unknown parameter [{param}] on mapper [_source] of type [null]"
                    )));
                }
            }
        }
        Ok(shown)
    }

    /// Whether requests see documents as they were sent.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        *self == Self::default()
    }

    /// Adds `_source` to a rendered mapping, without what is as it is by default.
    pub fn render(&self, out: &mut Map<String, Value>) {
        if self.is_whole() {
            return;
        }
        let mut shown = Map::new();
        if !self.enabled {
            shown.insert("enabled".to_owned(), json!(false));
        }
        for (name, patterns) in [("includes", &self.includes), ("excludes", &self.excludes)] {
            if !patterns.is_empty() {
                shown.insert(name.to_owned(), json!(patterns));
            }
        }
        out.insert("_source".to_owned(), shown.into());
    }

    /// What `update` makes of it. It can be given to an index that has none, but then changes no more.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` with OpenSearch's message for a change.
    pub fn merge(&mut self, update: Option<&Self>) -> Result<(), IndexError> {
        let Some(update) = update else {
            return Ok(());
        };
        if self.is_whole() {
            self.clone_from(update);
            return Ok(());
        }
        let list = |patterns: &[String]| format!("[{}]", patterns.join(", "));
        let changes = [
            (
                "enabled",
                self.enabled.to_string(),
                update.enabled.to_string(),
            ),
            ("includes", list(&self.includes), list(&update.includes)),
            ("excludes", list(&self.excludes), list(&update.excludes)),
        ];
        let changes = changes.iter().filter(|(_, from, to)| from != to);
        let changes: Vec<String> = changes
            .map(|(name, from, to)| {
                format!("\n\tCannot update parameter [{name}] from [{from}] to [{to}]")
            })
            .collect();
        if changes.is_empty() {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "Mapper for [_source] conflicts with existing mapper:{}",
            changes.concat()
        )))
    }

    /// `document` as requests see it.
    #[must_use]
    pub fn of(&self, document: Map<String, Value>) -> Map<String, Value> {
        let filter = SourceFilter {
            enabled: true,
            includes: self.includes.clone(),
            excludes: self.excludes.clone(),
        };
        filter.apply(document)
    }

    /// `document` as requests see it, with the values of the fields that `mappings` have stored: highlighting and
    /// `_termvectors` read those even when `_source` leaves them out.
    #[must_use]
    pub fn with_stored(
        &self,
        document: Map<String, Value>,
        mappings: &Mappings,
    ) -> Map<String, Value> {
        if self.is_whole() {
            return document;
        }
        let is_stored = |options: &Map<String, Value>| options.get("store") == Some(&json!(true));
        let stored = mappings.options.iter();
        let stored = stored.filter(|(_, options)| is_stored(options));
        let stored = SourceFilter {
            enabled: true,
            includes: stored.map(|(path, _)| path.clone()).collect(),
            excludes: Vec::new(),
        };
        let mut shown = Map::new();
        if !stored.includes.is_empty() {
            shown = stored.apply(document.clone());
        }
        if self.enabled {
            add(&mut shown, self.of(document));
        }
        shown
    }

    /// The text of a document as requests see it: empty when they see none.
    #[must_use]
    pub fn text<'a>(&self, document: &'a str) -> Cow<'a, str> {
        if !self.enabled {
            return Cow::Borrowed("");
        }
        if self.is_whole() {
            return Cow::Borrowed(document);
        }
        match serde_json::from_str(document) {
            Ok(document) => Cow::Owned(Value::Object(self.of(document)).to_string()),
            Err(_) => Cow::Borrowed(document),
        }
    }
}

/// Adds the fields of `other`, a part of the same document, to `part`. Where both have a list, that of `other` stays.
fn add(part: &mut Map<String, Value>, other: Map<String, Value>) {
    for (name, value) in other {
        match (part.get_mut(&name), value) {
            (Some(Value::Object(part)), Value::Object(other)) => add(part, other),
            (_, value) => {
                part.insert(name, value);
            }
        }
    }
}

/// A list of patterns. OpenSearch takes any value in it as text.
fn patterns(value: &Value) -> Result<Vec<String>, IndexError> {
    let Value::Array(items) = value else {
        return Err(IndexError::mapper_parsing(
            "[_source] takes [includes] and [excludes] as lists",
        ));
    };
    let text = |item: &Value| {
        item.as_str()
            .map_or_else(|| item.to_string(), str::to_owned)
    };
    Ok(items.iter().map(text).collect())
}

#[cfg(test)]
mod tests;
