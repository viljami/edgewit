//! `join` (ADR 0232): which documents of an index are the parents of which others.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/join/>
//!
//! The field is a `keyword` that holds the name of a document's relation; its type and its relations are kept in its options,
//! as those of `wildcard` are. Below it is a hidden `keyword` for each parent, `{field}#{parent}`, as in OpenSearch: a parent
//! has its own id there, and its children have that of their parent.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::{
    FieldType, MappingUpdate, Mappings, Properties, given as shared,
    options::{self, Options},
    wildcard,
};
use crate::{
    analysis::params,
    error::{ErrorKind, IndexError},
};

pub(super) const JOIN: &str = "join";
/// The type of the hidden fields.
pub(super) const PARENT: &str = "parent";
const RELATIONS: &str = "relations";
const EAGER: &str = "eager_global_ordinals";

/// The `join` field of an index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join<'a> {
    pub field: &'a str,
    /// The names of the children of each parent.
    pub relations: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

impl Join<'_> {
    /// The hidden field of the parent `name`.
    #[must_use]
    pub fn ids(&self, name: &str) -> String {
        format!("{}#{name}", self.field)
    }

    /// The parent that has `child`.
    #[must_use]
    pub fn parent_of(&self, child: &str) -> Option<&str> {
        let mut relations = self.relations.iter();
        relations.find_map(|(parent, children)| children.contains(child).then_some(*parent))
    }

    #[must_use]
    pub fn is_parent(&self, name: &str) -> bool {
        self.relations.contains_key(name)
    }
}

/// Reads the parameters of the field `name` at `path` into `options`.
///
/// # Errors
///
/// OpenSearch's for a field that is not at the root, relations that are none, and any other parameter.
pub(super) fn read(
    options: &mut Options,
    path: &str,
    name: &str,
    params: &Map<String, Value>,
) -> Result<(), IndexError> {
    let mut eager = true;
    let mut relations = BTreeMap::new();
    for (param, value) in params {
        match param.as_str() {
            EAGER => {
                eager = shared::flag(value).map_err(|why| {
                    IndexError::illegal_argument(format!("Could not convert [{EAGER}] to boolean"))
                        .with_caused_by(why)
                })?;
            }
            RELATIONS => relations = read_relations(value)?,
            _ => {}
        }
    }
    let known = ["type", RELATIONS, EAGER];
    if params.keys().any(|param| !known.contains(&param.as_str())) {
        return Err(options::unsupported(name, params, &known));
    }
    if path.contains('.') {
        return Err(IndexError::illegal_argument(format!(
            "join field [{path}] cannot be added inside an object or in a multi-field"
        )));
    }
    check_parents(path, &relations)?;
    let shown = relations.into_iter().map(|(parent, children)| {
        let children: Vec<Value> = children.into_iter().map(Value::from).collect();
        let shown = match <[Value; 1]>::try_from(children) {
            Ok([child]) => child,
            Err(children) => children.into(),
        };
        (parent, shown)
    });
    let shown: Map<String, Value> = shown.collect();
    let given = options.entry(path.to_owned()).or_default();
    given.insert(EAGER.to_owned(), eager.into());
    given.insert(RELATIONS.to_owned(), shown.into());
    Ok(())
}

type Relations = BTreeMap<String, BTreeSet<String>>;

fn read_relations(value: &Value) -> Result<Relations, IndexError> {
    let relations = match value {
        Value::Object(relations) => relations,
        Value::Null => {
            return Err(IndexError::of(
                ErrorKind::NullPointerException,
                "Cannot invoke \"Object.getClass()\" because \"node\" is null",
            ));
        }
        _ => {
            let package = if value.is_array() { "util" } else { "lang" };
            let class = shared::java_class(value);
            return Err(IndexError::parse(format!(
                "relations should be a hash but was of type: class java.{package}.{class}"
            )));
        }
    };
    let relations = relations.iter().map(|(parent, children)| {
        let children = match children {
            Value::Array(children) => children.iter().map(params::text).collect(),
            child => BTreeSet::from([params::text(child)]),
        };
        (parent.clone(), children)
    });
    Ok(relations.collect())
}

fn check_parents(path: &str, relations: &Relations) -> Result<(), IndexError> {
    let mut seen = BTreeSet::new();
    let twice: Vec<String> = relations
        .values()
        .flatten()
        .filter(|child| !seen.insert(*child))
        .map(|child| format!("[{child}] cannot have multiple parents"))
        .collect();
    if twice.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "invalid definition for join field [{path}]:\n[{}]",
        twice.join(", ")
    )))
}

/// The full names of the hidden fields of the `join` field at `path`, which `definition` shows.
pub(super) fn shown_parents(path: &str, definition: &Value) -> Vec<String> {
    if definition["type"] != JOIN {
        return Vec::new();
    }
    let relations = definition[RELATIONS].as_object();
    let parents = relations.into_iter().flat_map(Map::keys);
    parents.map(|name| format!("{path}#{name}")).collect()
}

/// Whether the field at `path` is one.
pub(super) fn is_marked(options: &Options, path: &str) -> bool {
    wildcard::marker(options, path) == Some(JOIN)
}

/// Whether the field at `path` is one of the hidden ones.
pub(super) fn is_parent(options: &Options, path: &str) -> bool {
    wildcard::marker(options, path) == Some(PARENT)
}

/// The `join` field that `options` have.
fn of(options: &Options) -> Option<Join<'_>> {
    let (field, given) = options.iter().find(|(path, _)| is_marked(options, path))?;
    let relations = given.get(RELATIONS)?.as_object()?;
    let relations = relations.iter().map(|(parent, children)| {
        let children = match children {
            Value::Array(children) => children.iter().filter_map(Value::as_str).collect(),
            child => child.as_str().into_iter().collect(),
        };
        (parent.as_str(), children)
    });
    Some(Join {
        field,
        relations: relations.collect(),
    })
}

/// Adds the hidden fields to `properties`, those of the root.
///
/// # Errors
///
/// OpenSearch's for more than one `join` field.
pub(super) fn settle(properties: &mut Properties, options: &mut Options) -> Result<(), IndexError> {
    let mut fields = options.keys().filter(|path| is_marked(options, path));
    if fields.nth(1).is_some() {
        return Err(more_than_one());
    }
    let Some(join) = of(options) else {
        return Ok(());
    };
    let hidden: Vec<String> = join.relations.keys().map(|name| join.ids(name)).collect();
    for path in hidden {
        let marked = Map::from_iter([("type".to_owned(), PARENT.into())]);
        options.insert(path.clone(), marked);
        properties.insert(path, FieldType::Keyword);
    }
    Ok(())
}

fn more_than_one() -> IndexError {
    IndexError::mapper_parsing("Field [_parent_join] is defined more than once")
}

impl Mappings {
    /// The `join` field at `path`, if it is one.
    #[must_use]
    pub fn join_at(&self, path: &str) -> Option<Join<'_>> {
        is_marked(&self.options, path).then(|| self.join())?
    }

    /// Whether the field at `path` is one that a `join` field has below it, which the mapping does not show.
    #[must_use]
    pub fn is_join_parent(&self, path: &str) -> bool {
        is_parent(&self.options, path)
    }

    /// Whether the field at `path` is a `join` field or one that is below it.
    #[must_use]
    pub fn is_joined(&self, path: &str) -> bool {
        is_marked(&self.options, path) || is_parent(&self.options, path)
    }

    /// The `join` field of the index.
    #[must_use]
    pub fn join(&self) -> Option<Join<'_>> {
        of(&self.options)
    }

    /// Whether the user's role hides `field`, that of a `join` field or of the ids below it. OpenSearch then finds no relatives.
    #[must_use]
    pub fn hides(&self, field: &str) -> bool {
        !self.properties.contains_key(field)
    }

    /// Refuses an `update` that takes a relation away, turns one around, or adds another `join` field.
    pub(super) fn check_relations(&self, update: &MappingUpdate) -> Result<(), IndexError> {
        let (Some(old), Some(new)) = (self.join(), of(&update.options)) else {
            return Ok(());
        };
        if old.field != new.field {
            return Err(more_than_one());
        }
        let field = old.field;
        let mut conflicts = Vec::new();
        for parent in old.relations.keys().filter(|name| !new.is_parent(name)) {
            conflicts.push(format!(
                "cannot remove parent [{parent}] in join field [{field}]"
            ));
        }
        for (parent, children) in &new.relations {
            let Some(kept) = old.relations.get(parent) else {
                if old.parent_of(parent).is_some() {
                    conflicts.push(format!(
                        "cannot create parent [{parent}] from an existing child"
                    ));
                }
                let turned = children.iter().filter(|child| old.is_parent(child));
                conflicts.extend(
                    turned.map(|child| {
                        format!("cannot create child [{child}] from an existing parent")
                    }),
                );
                continue;
            };
            conflicts.extend(
                kept.difference(children)
                    .map(|child| format!("cannot remove child [{child}] in join field [{field}]")),
            );
        }
        if conflicts.is_empty() {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "Mapper for [{field}] conflicts with existing mapping:\n[{}]",
            conflicts.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests;
