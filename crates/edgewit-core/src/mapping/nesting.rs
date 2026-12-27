//! What a `nested` object keeps to itself (ADR 0241). A field in one is a field of its objects alone, unless
//! `include_in_parent` or `include_in_root` gives its values to what the object is in too.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/nested/>

use serde_json::Value;

use super::{FieldType, MappingUpdate, Mappings, Options, Properties};
use crate::{
    document::preview,
    error::{ErrorKind, IndexError},
};

/// The marker that an object was mapped as `nested`.
pub(super) const NESTED: &str = "nested";
pub(super) const IN_PARENT: &str = "include_in_parent";
pub(super) const IN_ROOT: &str = "include_in_root";

/// Marks the object at `path` as `nested`.
pub(super) fn mark(options: &mut Options, path: &str) {
    set(options, path, "type", NESTED.into());
}

fn set(options: &mut Options, path: &str, param: &str, value: Value) {
    let given = options.entry(path.to_owned()).or_default();
    given.insert(param.to_owned(), value);
}

/// Reads `param`, [`IN_PARENT`] or [`IN_ROOT`], of the object at `path`; `false` for null. It means nothing on an object
/// that is not `nested`, and neither does `false`: they are not kept.
pub(super) fn include(
    options: &mut Options,
    path: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let is_on = match value {
        Value::Null => return Ok(false),
        _ if !is_marked(options, path) => false,
        Value::Bool(flag) => *flag,
        Value::String(text) if text == "true" => true,
        Value::String(text) if text == "false" => false,
        _ => {
            let shown = preview(value);
            let why =
                format!("Failed to parse value [{shown}] as only [true] or [false] are allowed.");
            let reason = format!("Could not convert [{path}.{param}] to boolean");
            let cause = IndexError::illegal_argument(why);
            return Err(IndexError::illegal_argument(reason).with_caused_by(cause));
        }
    };
    if is_on {
        set(options, path, param, Value::Bool(true));
    }
    Ok(true)
}

fn is_marked(options: &Options, path: &str) -> bool {
    let given = options.get(path).and_then(|options| options.get("type"));
    given.and_then(Value::as_str) == Some(NESTED)
}

fn is_on(options: &Options, path: &str, param: &str) -> bool {
    let given = options.get(path).and_then(|options| options.get(param));
    given.and_then(Value::as_bool).unwrap_or_default()
}

impl Mappings {
    /// Whether the object at `path` is mapped as `nested`.
    #[must_use]
    pub fn is_nested(&self, path: &str) -> bool {
        is_marked(&self.options, path)
    }

    /// Whether any object is `nested`.
    #[must_use]
    pub fn has_nested(&self) -> bool {
        self.nested().next().is_some()
    }

    /// The paths of the `nested` objects.
    pub fn nested(&self) -> impl Iterator<Item = &str> {
        let paths = self.options.keys().map(String::as_str);
        paths.filter(|path| self.is_nested(path))
    }

    /// The innermost `nested` object that the field at `path` is in.
    #[must_use]
    pub fn nested_scope<'a>(&self, path: &'a str) -> Option<&'a str> {
        let mut ends = path.rmatch_indices('.').map(|(end, _)| &path[..end]);
        ends.find(|object| self.is_nested(object))
    }

    /// Whether the objects at `scope`, or the documents when it is empty, have the values of the field at `path`.
    #[must_use]
    pub fn holds(&self, scope: &str, path: &str) -> bool {
        let mut at = path;
        while let Some(object) = self.nested_scope(at) {
            if object == scope || scope.is_empty() && is_on(&self.options, object, IN_ROOT) {
                return true;
            }
            if !is_on(&self.options, object, IN_PARENT) {
                return false;
            }
            at = object;
        }
        scope.is_empty()
    }

    /// Refuses an `update` of a user that changes what an object keeps to itself.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for one that becomes `nested` or stops to be, and its
    /// `mapper_exception` for another `include_in_parent` or `include_in_root`.
    pub fn check_nesting(&self, update: &MappingUpdate) -> Result<(), IndexError> {
        check(
            (&self.properties, &self.options),
            (&update.properties, &update.options),
            "",
        )
    }
}

fn check(
    (properties, options): (&Properties, &Options),
    (added, given): (&Properties, &Options),
    prefix: &str,
) -> Result<(), IndexError> {
    for (name, field) in added {
        let (FieldType::Object(added), Some(FieldType::Object(own))) =
            (field, properties.get(name))
        else {
            continue;
        };
        let path = format!("{prefix}{name}");
        let [from, to] = [options, given].map(|options| is_marked(options, &path));
        if from != to {
            let [from, to] = [from, to].map(|nested| if nested { "nested" } else { "non-nested" });
            return Err(IndexError::illegal_argument(format!(
                "cannot change object mapping from {from} to {to}"
            )));
        }
        for param in [IN_PARENT, IN_ROOT] {
            if is_on(options, &path, param) != is_on(given, &path, param) {
                return Err(IndexError::of(
                    ErrorKind::MapperException,
                    format!("the [{param}] parameter can't be updated on a nested object mapping"),
                ));
            }
        }
        check((own, options), (added, given), &format!("{path}."))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
