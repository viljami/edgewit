//! The document a pipeline changes, as OpenSearch's `IngestDocument` holds it: one map with the source's fields and
//! the metadata fields (`_index`, `_id`, `_routing`), and the `_ingest` map beside it. A field is a dotted path; a
//! path that starts with `_source.` names a source field, one that starts with `_ingest.` names an ingest field, and
//! a number in a path picks a list element. Errors carry OpenSearch's wording.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/accessing-data/>

use serde_json::{Map, Value};

use super::java;
use crate::error::IndexError;

/// The metadata fields a pipeline may read and change, besides the source's own fields.
pub const METADATA: &[&str] = &["_index", "_id", "_routing"];

/// What OpenSearch lets a pipeline set besides [`METADATA`], and Edgewit does not (ADR 0487).
pub const VERSIONS: [&str; 4] = [
    "_version",
    "_version_type",
    "_if_seq_no",
    "_if_primary_term",
];

/// One document going through a pipeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// The source's fields and the metadata fields: always an object.
    ctx: Value,
    /// `_ingest`: `timestamp`, the running `pipeline`, and the `on_failure_*` fields while a failure is handled.
    ingest: Value,
}

impl Document {
    /// A document of `index` with `id` and `routing`, and the source `source`, ingested at `timestamp`.
    #[must_use]
    pub fn new(
        source: Map<String, Value>,
        metadata: &[(&str, Option<String>)],
        timestamp: String,
    ) -> Self {
        let mut ctx = source;
        for (key, value) in metadata {
            if let Some(value) = value {
                ctx.insert((*key).to_owned(), Value::String(value.clone()));
            }
        }
        let mut ingest = Map::new();
        ingest.insert("timestamp".into(), Value::String(timestamp));
        Self {
            ctx: Value::Object(ctx),
            ingest: Value::Object(ingest),
        }
    }

    /// The source's fields and the metadata fields.
    #[must_use]
    pub fn ctx(&self) -> &Map<String, Value> {
        object(&self.ctx)
    }

    /// The source's fields and the metadata fields, to change.
    pub fn ctx_mut(&mut self) -> &mut Map<String, Value> {
        object_mut(&mut self.ctx)
    }

    /// The `_ingest` fields.
    #[must_use]
    pub fn ingest(&self) -> &Map<String, Value> {
        object(&self.ingest)
    }

    /// The `_ingest` fields, to change.
    pub fn ingest_mut(&mut self) -> &mut Map<String, Value> {
        object_mut(&mut self.ingest)
    }

    /// The source's fields and the metadata fields, as one map.
    #[must_use]
    pub fn into_ctx(self) -> Map<String, Value> {
        match self.ctx {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    /// Takes the metadata field `key` out of the document: its value as a string, `None` when unset or `null`.
    pub fn take_metadata(&mut self, key: &str) -> Option<String> {
        match self.ctx_mut().remove(key)? {
            Value::Null => None,
            Value::String(text) => Some(text),
            other => Some(java::to_string(&other)),
        }
    }

    /// Whether `path` names a value, `null` included.
    #[must_use]
    pub fn has(&self, path: &str) -> bool {
        self.get(path).is_ok()
    }

    /// The value at `path`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when a part of the path is missing or cannot be resolved.
    pub fn get(&self, path: &str) -> Result<&Value, IndexError> {
        let (root, keys) = self.split(path)?;
        let (last, parents) = keys.split_last().ok_or_else(|| empty_path(path))?;
        let mut current = root;
        for key in parents {
            current = resolve(current, key, path)?;
        }
        resolve(current, last, path)
    }

    /// The value at `path`, `None` when it is missing or `null`, if `ignore_missing`.
    ///
    /// # Errors
    ///
    /// Those of [`Document::get`] without `ignore_missing`, and `field [x] is null, cannot process it.` for `null`.
    pub fn get_present(
        &self,
        path: &str,
        ignore_missing: bool,
    ) -> Result<Option<&Value>, IndexError> {
        match self.get(path) {
            Ok(Value::Null) | Err(_) if ignore_missing => Ok(None),
            Ok(Value::Null) => Err(IndexError::illegal_argument(format!(
                "field [{path}] is null, cannot process it."
            ))),
            Ok(value) => Ok(Some(value)),
            Err(error) => Err(error),
        }
    }

    /// Sets `path` to `value`, creating the maps on the way.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when a parent is `null`, not a map or list, or a list index is wrong.
    pub fn set(&mut self, path: &str, value: Value) -> Result<(), IndexError> {
        self.put(path, value, None)
    }

    /// Appends `value` (each element of a list) to the list at `path`, which becomes a list when it is a single
    /// value or missing; a value already there is skipped unless `duplicates`.
    ///
    /// # Errors
    ///
    /// Those of [`Document::set`].
    pub fn append(&mut self, path: &str, value: Value, duplicates: bool) -> Result<(), IndexError> {
        self.put(path, value, Some(duplicates))
    }

    /// Removes the value at `path`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when it is missing.
    pub fn remove(&mut self, path: &str) -> Result<Value, IndexError> {
        let (root, keys) = self.split_mut(path)?;
        let (last, parents) = keys.split_last().ok_or_else(|| empty_path(path))?;
        let mut current = root;
        for key in parents {
            current = resolve_mut(current, key, path)?;
        }
        match current {
            Value::Object(map) => map.remove(*last).ok_or_else(|| not_present(last, path)),
            Value::Array(items) => {
                let at = index(last, items.len(), path)?;
                Ok(items.remove(at))
            }
            Value::Null => Err(IndexError::illegal_argument(format!(
                "cannot remove [{last}] from null as part of path [{path}]"
            ))),
            other => Err(IndexError::illegal_argument(format!(
                "cannot remove [{last}] from object of type [{}] as part of path [{path}]",
                java::type_name(other)
            ))),
        }
    }

    fn put(&mut self, path: &str, value: Value, append: Option<bool>) -> Result<(), IndexError> {
        let (root, keys) = self.split_mut(path)?;
        let (last, parents) = keys.split_last().ok_or_else(|| empty_path(path))?;
        let mut current = root;
        for key in parents {
            current = match current {
                Value::Object(map) => map
                    .entry((*key).to_owned())
                    .or_insert_with(|| Value::Object(Map::new())),
                Value::Array(items) => {
                    let at = index(key, items.len(), path)?;
                    &mut items[at]
                }
                Value::Null => {
                    return Err(IndexError::illegal_argument(format!(
                        "cannot set [{key}] with null parent as part of path [{path}]"
                    )));
                }
                other => return Err(parent_type(key, other, path)),
            };
        }
        let slot = match current {
            Value::Object(map) => {
                if append.is_none() {
                    map.insert((*last).to_owned(), value);
                    return Ok(());
                }
                map.entry((*last).to_owned())
                    .or_insert(Value::Array(Vec::new()))
            }
            Value::Array(items) => {
                let at = index(last, items.len(), path)?;
                &mut items[at]
            }
            Value::Null => {
                return Err(IndexError::illegal_argument(format!(
                    "cannot set [{last}] with null parent as part of path [{path}]"
                )));
            }
            other => return Err(parent_type(last, other, path)),
        };
        match append {
            None => *slot = value,
            Some(duplicates) => append_to(slot, value, duplicates),
        }
        Ok(())
    }

    fn split<'s, 'p>(&'s self, path: &'p str) -> Result<(&'s Value, Vec<&'p str>), IndexError> {
        let (ingest, keys) = keys(path)?;
        Ok((if ingest { &self.ingest } else { &self.ctx }, keys))
    }

    fn split_mut<'s, 'p>(
        &'s mut self,
        path: &'p str,
    ) -> Result<(&'s mut Value, Vec<&'p str>), IndexError> {
        let (ingest, keys) = keys(path)?;
        Ok((
            if ingest {
                &mut self.ingest
            } else {
                &mut self.ctx
            },
            keys,
        ))
    }
}

/// The map of an object value; the document's two roots are always objects.
fn object(value: &Value) -> &Map<String, Value> {
    static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    value.as_object().unwrap_or(&EMPTY)
}

fn object_mut(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    match value {
        Value::Object(map) => map,
        _ => unreachable!("set to an object above"),
    }
}

/// Whether `path` names an `_ingest` field, and its keys without the `_ingest.` or `_source.` prefix.
fn keys(path: &str) -> Result<(bool, Vec<&str>), IndexError> {
    if path.is_empty() {
        return Err(empty_path(path));
    }
    let (ingest, rest) = if let Some(rest) = path.strip_prefix("_ingest.") {
        (true, rest)
    } else if let Some(rest) = path.strip_prefix("_source.") {
        (false, rest)
    } else {
        (false, path)
    };
    Ok((ingest, rest.split('.').collect()))
}

/// The value `key` names in `current`.
fn resolve<'a>(current: &'a Value, key: &str, path: &str) -> Result<&'a Value, IndexError> {
    match current {
        Value::Object(map) => map.get(key).ok_or_else(|| not_present(key, path)),
        Value::Array(items) => Ok(&items[index(key, items.len(), path)?]),
        Value::Null => Err(IndexError::illegal_argument(format!(
            "cannot resolve [{key}] from null as part of path [{path}]"
        ))),
        other => Err(IndexError::illegal_argument(format!(
            "cannot resolve [{key}] from object of type [{}] as part of path [{path}]",
            java::type_name(other)
        ))),
    }
}

fn resolve_mut<'a>(
    current: &'a mut Value,
    key: &str,
    path: &str,
) -> Result<&'a mut Value, IndexError> {
    match current {
        Value::Object(map) => map.get_mut(key).ok_or_else(|| not_present(key, path)),
        Value::Array(items) => {
            let at = index(key, items.len(), path)?;
            Ok(&mut items[at])
        }
        Value::Null => Err(IndexError::illegal_argument(format!(
            "cannot resolve [{key}] from null as part of path [{path}]"
        ))),
        other => Err(IndexError::illegal_argument(format!(
            "cannot resolve [{key}] from object of type [{}] as part of path [{path}]",
            java::type_name(other)
        ))),
    }
}

/// The list position `key` names in a list of `len` elements.
fn index(key: &str, len: usize, path: &str) -> Result<usize, IndexError> {
    let at: i64 = key.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "[{key}] is not an integer, cannot be used as an index as part of path [{path}]"
        ))
    })?;
    usize::try_from(at)
        .ok()
        .filter(|at| *at < len)
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "[{at}] is out of bounds for array with length [{len}] as part of path [{path}]"
            ))
        })
}

/// Adds `value`, or each element of a list, to `slot`, which becomes a list.
fn append_to(slot: &mut Value, value: Value, duplicates: bool) {
    if !slot.is_array() {
        let single = std::mem::take(slot);
        *slot = Value::Array(vec![single]);
    }
    let Value::Array(items) = slot else {
        return;
    };
    let added = match value {
        Value::Array(values) => values,
        single => vec![single],
    };
    for value in added {
        if duplicates || !items.contains(&value) {
            items.push(value);
        }
    }
}

fn not_present(key: &str, path: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "field [{key}] not present as part of path [{path}]"
    ))
}

fn parent_type(key: &str, parent: &Value, path: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "cannot set [{key}] with parent object of type [{}] as part of path [{path}]",
        java::type_name(parent)
    ))
}

fn empty_path(_path: &str) -> IndexError {
    IndexError::illegal_argument("path cannot be null nor empty")
}

#[cfg(test)]
mod tests;
