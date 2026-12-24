//! `copy_to` (ADR 0203): the index has a field's values once more in other fields, which `_source` does not show. A copy
//! is not copied further.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/copy-to/>
//!
//! [`Mappings::with_copies`] writes the copies into the document, so that checking it, mapping its new fields and
//! indexing it read them as any other value.

use std::borrow::Cow;

use serde_json::{Map, Value};

use super::{FieldType, Mappings, Properties};
use crate::{
    document::{join, preview},
    error::IndexError,
    fields,
};

pub(super) const PARAM: &str = "copy_to";

type Object = Map<String, Value>;

/// The paths `value` names, as `GET` shows them; `None` when it names none.
pub(super) fn parse(value: &Value) -> Option<Value> {
    let paths: Vec<Value> = match value {
        Value::Array(items) => items.iter().map(|item| preview(item).into()).collect(),
        other => vec![preview(other).into()],
    };
    (!paths.is_empty()).then(|| paths.into())
}

/// Copies on their way to the object that has their field: the path of the field, and the value.
type Copies = Vec<(String, Value)>;

impl Mappings {
    /// The fields that the values of the one at `path` are copied to.
    pub(crate) fn copied_to(&self, path: &str) -> impl Iterator<Item = &str> {
        let given = self.options.get(path).and_then(|given| given.get(PARAM));
        given
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    fn copies(&self) -> bool {
        self.options.values().any(|given| given.contains_key(PARAM))
    }

    /// `document` with the copies of its values.
    #[must_use]
    pub fn with_copies<'a>(&self, document: &'a Object) -> Cow<'a, Object> {
        if !self.copies() {
            return Cow::Borrowed(document);
        }
        let mut out = document.clone();
        let mut found = Copies::new();
        self.copy_object(&self.properties, "", &mut out, &mut found);
        for (path, value) in found {
            self.add(&mut out, path.clone(), &path, value);
        }
        Cow::Owned(out)
    }

    /// `value`, an object of the `nested` field at `path`, with the copies that stay in it.
    #[must_use]
    pub(crate) fn with_copies_in<'a>(&self, path: &str, value: &'a Value) -> Cow<'a, Value> {
        let Some(FieldType::Object(properties)) = fields::lookup(self, path) else {
            return Cow::Borrowed(value);
        };
        if !self.copies() {
            return Cow::Borrowed(value);
        }
        let mut out = value.clone();
        self.copy_nested(properties, path, &mut out, &mut Copies::new());
        Cow::Owned(out)
    }

    /// The alias that a value of `document` is copied to, if there is one; `copied` is the document with its copies.
    pub(crate) fn alias_copied_to(&self, document: &Object, copied: &Object) -> Option<&str> {
        let targets = self.options.keys().flat_map(|path| self.copied_to(path));
        let mut added =
            targets.filter(|path| copied.contains_key(*path) && !document.contains_key(*path));
        added.find(|path| {
            let field = fields::lookup_in(&self.properties, path);
            matches!(field, Some(FieldType::Alias(_)))
        })
    }

    fn copy_object(
        &self,
        properties: &Properties,
        path: &str,
        object: &mut Object,
        found: &mut Copies,
    ) {
        for (key, value) in object {
            self.copy_field(properties, path, key, value, found);
        }
    }

    fn copy_field(
        &self,
        properties: &Properties,
        path: &str,
        key: &str,
        value: &mut Value,
        found: &mut Copies,
    ) {
        let (head, rest) = match key.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (key, None),
        };
        let full = join(path, head);
        match (properties.get(head), rest) {
            _ if !self.enabled(&full) => {}
            (Some(FieldType::Object(inner)), Some(rest)) => {
                self.copy_field(inner, &full, rest, value, found);
            }
            (Some(FieldType::Object(inner)), None) if self.is_nested(&full) => {
                self.copy_nested(inner, &full, value, found);
            }
            (Some(FieldType::Object(inner)), None) => {
                each_object(value, &mut |object| {
                    self.copy_object(inner, &full, object, found);
                });
            }
            (Some(leaf), None) => {
                for target in self.copied_to(&full) {
                    each_value(leaf.main(), value, &mut |value| {
                        found.push((target.to_owned(), value.clone()));
                    });
                }
            }
            _ => {}
        }
    }

    /// Each object of the `nested` field at `path`: it keeps the copies to its own fields.
    fn copy_nested(
        &self,
        properties: &Properties,
        path: &str,
        value: &mut Value,
        found: &mut Copies,
    ) {
        each_object(value, &mut |object| {
            let mut own = Copies::new();
            self.copy_object(properties, path, object, &mut own);
            for (target, value) in own {
                let inside = target
                    .strip_prefix(path)
                    .and_then(|rest| rest.strip_prefix('.'));
                match inside {
                    Some(key) => self.add(object, key.to_owned(), &target, value),
                    None => found.push((target, value)),
                }
            }
        });
    }

    /// Adds `value` to those that `object` has under `key`, the field at `path`.
    fn add(&self, object: &mut Object, key: String, path: &str, value: Value) {
        let Some(current) = object.get_mut(&key) else {
            object.insert(key, value);
            return;
        };
        let is_point = fields::lookup_in(&self.properties, path)
            .is_some_and(|field| fields::is_coordinates(field, current));
        match current {
            Value::Array(items) if !is_point => items.push(value),
            _ => *current = Value::Array(vec![current.take(), value]),
        }
    }

    /// Checks where the fields are copied to.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a copy from or to a multi-field, to an object, or into a `nested`
    /// object that the field is not in.
    pub fn check_copies(&self) -> Result<(), IndexError> {
        for path in self.options.keys() {
            for target in self.copied_to(path) {
                self.check_copy(path, target)
                    .map_err(IndexError::illegal_argument)?;
            }
        }
        Ok(())
    }

    fn check_copy(&self, path: &str, target: &str) -> Result<(), String> {
        if self.is_multi_field(path) {
            return Err(format!(
                "[copy_to] may not be used to copy from a multi-field: [{path}]"
            ));
        }
        if self.is_multi_field(target) {
            return Err(format!(
                "[copy_to] may not be used to copy to a multi-field: [{target}]"
            ));
        }
        if let Some(FieldType::Object(_)) = fields::lookup_in(&self.properties, target) {
            return Err(format!(
                "Cannot copy to field [{target}] since it is mapped as an object"
            ));
        }
        let [from, to] = [path, target].map(|path| self.nested_parent(path));
        let reaches = to.is_none_or(|to| {
            from.is_some_and(|from| {
                from.strip_prefix(to)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
        });
        if reaches {
            return Ok(());
        }
        Err(format!(
            "Illegal combination of [copy_to] and [nested] mappings: [copy_to] may only copy data to the current nested \
             document or any of its parents, however one [copy_to] directive is trying to copy data from nested object \
             [{}] to [{}]",
            from.unwrap_or("null"),
            to.unwrap_or("null")
        ))
    }

    /// Whether the field at `path` is under one that is no object.
    fn is_multi_field(&self, path: &str) -> bool {
        let parent = path
            .rsplit_once('.')
            .and_then(|(parent, _)| fields::lookup_in(&self.properties, parent));
        parent.is_some_and(|parent| !matches!(parent, FieldType::Object(_)))
    }

    /// The nearest `nested` object that the field at `path` is in.
    fn nested_parent<'a>(&self, path: &'a str) -> Option<&'a str> {
        path.rmatch_indices('.')
            .map(|(dot, _)| &path[..dot])
            .find(|parent| self.is_nested(parent))
    }
}

fn each_object(value: &mut Value, visit: &mut impl FnMut(&mut Object)) {
    match value {
        Value::Object(object) => visit(object),
        Value::Array(items) => {
            for item in items {
                each_object(item, visit);
            }
        }
        _ => {}
    }
}

fn each_value(field: &FieldType, value: &Value, visit: &mut impl FnMut(&Value)) {
    match value {
        Value::Array(items) if !fields::is_coordinates(field, value) => {
            for item in items {
                each_value(field, item, visit);
            }
        }
        _ => visit(value),
    }
}

#[cfg(test)]
mod tests;
