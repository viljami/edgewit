//! `flat_object` (ADR 0198): a whole object in one field, whose keys the mapping does not know. A document's keys never
//! add a field, however many there are.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/flat-object/>
//!
//! Each value in the object is a `keyword` twice: of the field itself, and of its own path in the object. A search
//! therefore asks both as it asks any `keyword` ([`crate::fields::lookup`]).

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::{
    FieldType, Mappings,
    options::{self, Options},
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
};

/// How many paths one document may have. Each is a column of its own.
const MAX_PATHS: usize = 100_000;

/// How many bytes the paths of all values of one document may have: each value is kept with its path.
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) const FLAT: &str = "flat_object";

/// Reads the `params` of the field `name` at `path` into `options`.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` for a parameter other than `index`.
pub(super) fn read(
    options: &mut Options,
    path: &str,
    name: &str,
    params: &Map<String, Value>,
) -> Result<(), IndexError> {
    if params
        .keys()
        .any(|param| !["type", "index"].contains(&param.as_str()))
    {
        return Err(options::unsupported(name, params, &["type", "index"]));
    }
    if let Some(value) = params.get("index") {
        options::leaf_param(options, path, "index", value)?;
        // `GET` shows only what differs from the default.
        if let Some(given) = options.get_mut(path) {
            given.retain(|_, value| *value == Value::Bool(false));
        }
    }
    Ok(())
}

/// Adds each value in the `flat_object` at `path` to `add`, with its own path.
pub fn walk(path: &str, value: &Value, add: &mut impl FnMut(&str, String)) {
    match value {
        Value::Null => {}
        Value::Object(object) => {
            for (key, value) in object {
                walk(&format!("{path}.{key}"), value, add);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(path, item, add);
            }
        }
        Value::String(text) => add(path, text.clone()),
        Value::Number(_) | Value::Bool(_) => add(path, value.to_string()),
    }
}

/// The paths in the `flat_object` fields of one document.
#[derive(Debug, Default)]
pub struct Paths {
    seen: HashSet<String>,
    bytes: usize,
}

impl Paths {
    /// Adds those of `value`, given to the field at `path`.
    ///
    /// # Errors
    ///
    /// The document has too many, or they are too long.
    pub fn add(&mut self, path: &str, value: &Value) -> Result<(), IndexError> {
        match value {
            Value::Object(object) => object
                .iter()
                .try_for_each(|(key, value)| self.add(&format!("{path}.{key}"), value)),
            Value::Array(items) => items.iter().try_for_each(|item| self.add(path, item)),
            Value::Null => Ok(()),
            _ => {
                self.bytes += path.len();
                if !self.seen.contains(path) {
                    self.seen.insert(path.to_owned());
                }
                if self.seen.len() > MAX_PATHS || self.bytes > MAX_BYTES {
                    return Err(IndexError::mapper_parsing(format!(
                        "The flat_object fields of a document can have {MAX_PATHS} different paths, and the paths of \
                         all their values {MAX_BYTES} bytes. This document has more."
                    )));
                }
                Ok(())
            }
        }
    }
}

/// OpenSearch's error for a `value` that is no object, given to the field at `path`.
#[must_use]
pub fn not_an_object(path: &str, value: &Value) -> IndexError {
    let kind = match value {
        Value::String(_) => "STRING",
        Value::Number(_) => "NUMBER",
        _ => "BOOLEAN",
    };
    IndexError::of_kind(
        ErrorKind::ParsingException,
        format!("[{path}] unexpected token [VALUE_{kind}] in flat_object field value"),
    )
}

impl Mappings {
    /// The path of the `flat_object` that has the field at `path`, which is no alias, or is it.
    #[must_use]
    pub fn flat<'a>(&self, path: &'a str) -> Option<&'a str> {
        let is_flat = |path: &str| {
            matches!(
                fields::lookup_in(&self.properties, path),
                Some(FieldType::FlatObject)
            )
        };
        // A path inside the object is of its type too, so the shortest one that is flat is the field.
        let ends = path.match_indices('.').map(|(dot, _)| dot);
        ends.chain([path.len()])
            .map(|end| &path[..end])
            .find(|start| is_flat(start))
    }

    /// The parameters of the field at `path`: those of its `flat_object` for one inside it.
    pub(super) fn given(&self, path: &str) -> Option<&Map<String, Value>> {
        if self.options.is_empty() {
            return None;
        }
        let own = self.options.get(path);
        own.or_else(|| self.options.get(self.flat(path)?))
    }
}

#[cfg(test)]
mod tests;
