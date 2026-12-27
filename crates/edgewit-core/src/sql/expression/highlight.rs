//! `highlight(field, pre_tags='<b>', post_tags='</b>')` of SQL (ADR 0407): the parts of a text that the full-text functions of
//! the statement find, as a search highlights them.

use serde_json::{Map, Value, json};

use super::bind::{Bound, Fields, Node};
use crate::{
    catalog::glob_matches,
    sql::{SqlError, kind::Kind},
};

/// A call of `highlight`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    /// A field, or a pattern of several.
    pub field: String,
    /// `pre_tags` and `post_tags`, as written.
    pub tags: Vec<(String, String)>,
}

impl Highlight {
    /// Whether `name` is one of the options that the function has.
    #[must_use]
    pub fn takes(name: &str) -> bool {
        matches!(name, "pre_tags" | "post_tags")
    }

    fn is_pattern(&self) -> bool {
        self.field.contains('*')
    }

    /// The function typed on fields of the types `field` gives: a list of parts for a field, an object of such lists for a
    /// pattern.
    pub(super) fn bound(&self, field: Fields) -> Result<Bound, SqlError> {
        let kind = if self.is_pattern() {
            Kind::PartsByField
        } else {
            field(&self.field)?;
            Kind::Parts
        };
        Ok(Bound::new(kind, Node::Highlight(self.field.clone())))
    }

    /// Adds what a search highlights for the function to `fields`.
    pub fn request(&self, fields: &mut Map<String, Value>) {
        let tags = self.tags.iter();
        let tags = tags.map(|(name, value)| (name.clone(), json!([value])));
        fields.insert(self.field.clone(), Value::Object(tags.collect()));
    }
}

/// The parts of `field`, or of the fields of a pattern, among those that a hit has: `NULL` where it has none.
pub(super) fn parts(field: &str, found: Value) -> Value {
    let Value::Object(mut found) = found else {
        return Value::Null;
    };
    if !field.contains('*') {
        return found.remove(field).unwrap_or_default();
    }
    found.retain(|name, _| glob_matches(field, name));
    if found.is_empty() {
        Value::Null
    } else {
        found.into()
    }
}

#[cfg(test)]
mod tests;
