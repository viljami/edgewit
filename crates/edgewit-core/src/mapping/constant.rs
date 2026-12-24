//! `constant_keyword` (ADR 0226): a `keyword` with one value, which every document of the index has.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/constant-keyword/>
//!
//! Its name and value are kept in the field's options, as those of `wildcard` are.

use serde_json::{Map, Value};

use super::{
    FieldType, Mappings,
    options::{self, Options},
    wildcard,
};
use crate::{
    analysis::params,
    error::{ErrorKind, IndexError},
};

pub(super) const CONSTANT: &str = "constant_keyword";
const VALUE: &str = "value";

/// Reads the parameters of the field `name` at `path` into `options`.
///
/// # Errors
///
/// OpenSearch's for a field without a text as its value, and for any other parameter.
pub(super) fn read(
    options: &mut Options,
    path: &str,
    name: &str,
    params: &Map<String, Value>,
) -> Result<(), IndexError> {
    let refused =
        |why: &str| IndexError::of(ErrorKind::ParseException, format!("Field [{name}] {why}"));
    let value = params
        .get(VALUE)
        .ok_or_else(|| refused("is missing required parameter [value]"))?;
    if !value.is_string() {
        return Err(refused("is expected to be a string value"));
    }
    if params.len() > 2 {
        return Err(options::unsupported(name, params, &["type", VALUE]));
    }
    let given = options.entry(path.to_owned()).or_default();
    given.insert(VALUE.to_owned(), value.clone());
    Ok(())
}

/// Whether the field at `path` is one.
pub(super) fn is_marked(options: &Options, path: &str) -> bool {
    wildcard::marker(options, path) == Some(CONSTANT)
}

/// The value of the field at `path`, if it is one.
pub(super) fn value_of<'a>(options: &'a Options, path: &str) -> Option<&'a str> {
    if !is_marked(options, path) {
        return None;
    }
    options.get(path)?.get(VALUE)?.as_str()
}

impl Mappings {
    /// The value that `field`, at `path`, has in every document.
    #[must_use]
    pub fn constant(&self, field: &FieldType, path: &str) -> Option<&str> {
        matches!(field, FieldType::Keyword)
            .then(|| value_of(&self.options, path))
            .flatten()
    }

    /// The fields that have the same value in every document, and it. One in a `nested` object belongs to no document.
    pub fn constants(&self) -> impl Iterator<Item = (&str, &str)> {
        let all = self.options.keys();
        let values = all.filter_map(|path| Some((path.as_str(), value_of(&self.options, path)?)));
        values.filter(|(path, _)| {
            let mut parents = path.match_indices('.').map(|(dot, _)| &path[..dot]);
            !parents.any(|parent| self.is_nested(parent))
        })
    }
}

/// Why a document cannot have `given` in the field at `path`, whose value is `constant`.
pub(crate) fn misfit(path: &str, constant: &str, given: &Value) -> Option<IndexError> {
    let why = match given {
        Value::Null => "a value".to_owned(),
        _ if params::text(given) == constant => return None,
        _ => format!("a value of [{constant}]"),
    };
    Some(IndexError::illegal_argument(format!(
        "constant keyword field [{path}] must have {why}"
    )))
}

#[cfg(test)]
mod tests;
