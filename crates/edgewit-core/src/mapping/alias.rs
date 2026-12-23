//! Field aliases (ADR 0182): a field of the type `alias` is another name for the field at its `path`. It holds no
//! values: what a search asks of it, it asks of that field.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/alias/>

use std::borrow::Cow;

use serde_json::{Map, Value};

use super::{FieldType, Mappings, Properties};
use crate::{error::IndexError, fields};

/// The name of the type.
pub(super) const ALIAS: &str = "alias";

/// The alias named `name`, from its mapping `params`.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` without a `path`, or with anything else.
pub(super) fn parse(name: &str, params: &Map<String, Value>) -> Result<FieldType, IndexError> {
    let Some(path) = params.get("path") else {
        return Err(IndexError::mapper_parsing(format!(
            "The [path] property must be specified for field [{name}]."
        )));
    };
    let others: Vec<String> = params
        .iter()
        .filter(|(param, _)| !["type", "path"].contains(&param.as_str()))
        .map(|(param, value)| format!(" [{param} : {}]", shown(value)))
        .collect();
    if !others.is_empty() {
        return Err(IndexError::mapper_parsing(format!(
            "Mapping definition for [{name}] has unsupported parameters: {}",
            others.concat()
        )));
    }
    Ok(FieldType::Alias(shown(path)))
}

fn shown(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// OpenSearch's error for a document with a value for the alias at `path`.
pub(crate) fn not_writable(path: &str) -> IndexError {
    let cause = IndexError::illegal_argument(format!("Cannot write to a field alias [{path}]."));
    IndexError::mapper_parsing("failed to parse").with_caused_by(cause)
}

/// The error for a value that `copy_to` sends to the alias at `path`.
pub(crate) fn no_copy(path: &str) -> IndexError {
    let cause = IndexError::illegal_argument(format!("Cannot copy to a field alias [{path}]."));
    IndexError::mapper_parsing("failed to parse").with_caused_by(cause)
}

impl Mappings {
    /// The path of the field that `path` stands for: that of its target for an alias, or for a path inside the
    /// `flat_object` that an alias names, and its own for any other.
    #[must_use]
    pub fn target<'a>(&'a self, path: &'a str) -> Cow<'a, str> {
        let alias = |path: &str| match fields::lookup_in(&self.properties, path) {
            Some(FieldType::Alias(target)) => Some(target.as_str()),
            _ => None,
        };
        if let Some(target) = alias(path) {
            return target.into();
        }
        let inside = path.match_indices('.').find_map(|(dot, _)| {
            let target = alias(&path[..dot])?;
            let field = fields::lookup_in(&self.properties, target)?;
            matches!(field, FieldType::FlatObject).then(|| format!("{target}{}", &path[dot..]))
        });
        inside.map_or(path.into(), Cow::Owned)
    }

    /// Whether any field is an alias.
    #[must_use]
    pub fn has_aliases(&self) -> bool {
        fn any(properties: &Properties) -> bool {
            properties.values().any(|field| match field {
                FieldType::Alias(_) => true,
                FieldType::Object(inner) => any(inner),
                _ => false,
            })
        }
        any(&self.properties)
    }

    /// The aliases and their targets, by name.
    #[must_use]
    pub fn aliases(&self) -> Vec<(String, &str)> {
        if !self.has_aliases() {
            return Vec::new();
        }
        let targets = fields::leaves(self)
            .into_iter()
            .filter_map(|path| match fields::lookup_in(&self.properties, &path)? {
                FieldType::Alias(target) => Some((path, target.as_str())),
                _ => None,
            });
        targets.collect()
    }

    /// Forgets the aliases of the fields that are `hidden`.
    pub fn drop_aliases(&mut self, hidden: &dyn Fn(&str) -> bool) {
        fn drop_in(properties: &mut Properties, hidden: &dyn Fn(&str) -> bool) {
            properties.retain(|_, field| match field {
                FieldType::Alias(target) => !hidden(target),
                FieldType::Object(inner) => {
                    drop_in(inner, hidden);
                    true
                }
                _ => true,
            });
        }
        drop_in(&mut self.properties, hidden);
    }

    /// Checks that every alias stands for a field.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_parsing_exception` for an alias of nothing, itself, an object or another alias, and its
    /// `illegal_argument_exception` for one that is not in the same `nested` object as its target.
    pub fn check_aliases(&self) -> Result<(), IndexError> {
        for (alias, target) in self.aliases() {
            let invalid = |why: &str| {
                format!("Invalid [path] value [{target}] for field alias [{alias}]: {why}")
            };
            let why = match fields::lookup_in(&self.properties, target) {
                Some(FieldType::Alias(_)) if alias == target => "an alias cannot refer to itself.",
                Some(FieldType::Alias(_)) => "an alias cannot refer to another alias.",
                None | Some(FieldType::Object(_)) => {
                    "an alias must refer to an existing field in the mappings."
                }
                Some(_) => {
                    let (own, other) = (self.nested_scope(&alias), self.nested_scope(target));
                    if own == other {
                        continue;
                    }
                    let start = "an alias must have the same nested scope as its target.";
                    let own = own.map_or("The alias is not nested".to_owned(), |own| {
                        format!("The alias's nested scope is [{own}]")
                    });
                    let other = other.map_or("the target is not nested".to_owned(), |other| {
                        format!("the target's nested scope is [{other}]")
                    });
                    return Err(IndexError::illegal_argument(invalid(&format!(
                        "{start} {own}, but {other}."
                    ))));
                }
            };
            return Err(IndexError::mapper_parsing(invalid(why)));
        }
        Ok(())
    }

    /// The innermost `nested` object that the field at `path` is in.
    fn nested_scope<'a>(&self, path: &'a str) -> Option<&'a str> {
        let ends = path.rmatch_indices('.').map(|(end, _)| &path[..end]);
        ends.into_iter().find(|object| self.is_nested(object))
    }
}

#[cfg(test)]
mod tests;
