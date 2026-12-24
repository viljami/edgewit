//! `index.mapping.ignore_conflicts` (ADR 0163): the fields of a document whose value the mapping cannot take, such as a text
//! for an object. The index leaves such a field out of the document, with everything under it, and `_ignored` names it.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::{is_coordinates, is_number, is_reserved};
use crate::{
    document,
    mapping::{FieldType, Mappings, Properties},
};

/// The paths of the fields that conflict with the mapping, in any of their values.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Conflicts(BTreeSet<String>);

impl Conflicts {
    /// Those of `document`; none when the index does not ignore them.
    #[must_use]
    pub fn of(mappings: &Mappings, document: &Map<String, Value>) -> Self {
        let mut found = Self::default();
        if mappings.skips.conflicts {
            let mut walk = Walk {
                mappings,
                found: &mut found.0,
            };
            walk.object(&mappings.properties, "", document);
        }
        found
    }

    /// Whether the field at `path` conflicts, or an object that it is in.
    #[must_use]
    pub fn cover(&self, path: &str) -> bool {
        !self.0.is_empty()
            && (self.0.contains(path)
                || path
                    .match_indices('.')
                    .any(|(dot, _)| self.0.contains(&path[..dot])))
    }

    /// Whether no field conflicts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Their paths, in order.
    pub fn into_paths(self) -> impl Iterator<Item = String> {
        self.0.into_iter()
    }
}

struct Walk<'a> {
    mappings: &'a Mappings,
    found: &'a mut BTreeSet<String>,
}

impl Walk<'_> {
    fn object(&mut self, properties: &Properties, path: &str, object: &Map<String, Value>) {
        for (key, value) in object {
            self.field(properties, path, key, value);
        }
    }

    fn field(&mut self, properties: &Properties, path: &str, key: &str, value: &Value) {
        let (head, rest) = match key.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (key, None),
        };
        let full = document::join(path, head);
        if is_reserved(&full) || !self.mappings.enabled(&full) {
            return;
        }
        match (properties.get(head), rest) {
            (None, _) => {}
            (Some(FieldType::Object(inner)), Some(rest)) => self.field(inner, &full, rest, value),
            (Some(FieldType::Object(inner)), None) => self.objects(inner, &full, value),
            (Some(leaf), None)
                if self.mappings.skips_malformed(&full)
                    || takes(self.seen(&full, leaf.main()), value) => {}
            (Some(_), _) => {
                self.found.insert(full);
            }
        }
    }

    /// What the field at `path` takes: any text, for one that counts words.
    fn seen<'a>(&self, path: &str, field: &'a FieldType) -> &'a FieldType {
        if self.mappings.counter(field, path).is_some() {
            &FieldType::Keyword
        } else {
            field
        }
    }

    /// The `value` of the object at `path`.
    fn objects(&mut self, properties: &Properties, path: &str, value: &Value) {
        match value {
            Value::Null => {}
            Value::Object(object) => self.object(properties, path, object),
            Value::Array(items) => {
                for item in items {
                    self.objects(properties, path, item);
                }
            }
            _ => {
                self.found.insert(path.to_owned());
            }
        }
    }
}

/// Whether `field` takes `value`, and each value of a list.
fn takes(field: &FieldType, value: &Value) -> bool {
    match value {
        Value::Null => true,
        _ if matches!(field, FieldType::Completion(_) | FieldType::Knn(_)) => true,
        Value::Array(items) if !is_coordinates(field, value) => {
            items.iter().all(|item| takes(field, item))
        }
        Value::String(text) if text.is_empty() && is_number(field) => true,
        _ => document::fits(field, value),
    }
}

#[cfg(test)]
mod tests;
