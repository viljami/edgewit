//! Field masking applied to a search (ADR 0040): the string values of masked fields are shown as their mask in
//! `_source` (of hits, `top_hits` and gets), and so in `fields`, `docvalue_fields` and highlights, which Edgewit reads
//! from it. What the security layer masks with is behind [`Mask`], so this crate needs no hashing.
//!
//! Aggregations, sorts, collapsing and suggestions read a field's indexed values, which are not masked: a search that
//! uses a masked field in them, or a script, which could read any field, is refused ([`in_use`]). So is `explain`, which
//! names the words that a query found.

use std::{fmt, slice, sync::Arc};

use serde_json::{Map, Value};

use crate::{
    fields,
    mapping::{FieldType, Mappings},
};

/// How the string values of some fields are masked.
pub trait Mask: fmt::Debug + Send + Sync {
    /// Whether the field at the dotted `path` is masked.
    fn masks(&self, path: &str) -> bool;

    /// The masked form of `value`, a string of the field at `path`, or `None` when the field is not masked.
    fn mask(&self, path: &str, value: &str) -> Option<String>;
}

/// How a refusal names `explain`.
const EXPLAIN: &str = "[explain]";

/// A shared [`Mask`], compared by identity, so an [`crate::catalog::IndexMeta`] that holds one stays comparable.
#[derive(Debug, Clone)]
pub struct Masked(pub Arc<dyn Mask>);

impl PartialEq for Masked {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Masked {}

/// `source`, a document of an index with `mappings`, with the string values of masked fields masked. Arrays keep their
/// field's path, and so does an object where the mapping has a value, which an index can leave out (ADR 0163).
#[must_use]
pub fn source(
    mask: &dyn Mask,
    mappings: &Mappings,
    source: Map<String, Value>,
) -> Map<String, Value> {
    object((mask, mappings), source, "")
}

/// What masks a document, and the mappings of its index.
type Masking<'a> = (&'a dyn Mask, &'a Mappings);

fn object(masking: Masking<'_>, object: Map<String, Value>, prefix: &str) -> Map<String, Value> {
    object
        .into_iter()
        .map(|(name, value)| {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            let value = masked(masking, value, &path);
            (name, value)
        })
        .collect()
}

fn masked(masking: Masking<'_>, value: Value, path: &str) -> Value {
    let (mask, mappings) = masking;
    match value {
        Value::Object(inner) if is_value(mappings, path) && mask.masks(path) => Value::Object(
            inner
                .into_iter()
                .map(|(name, value)| (name, all_masked(mask, value, path)))
                .collect(),
        ),
        Value::Object(inner) => Value::Object(object(masking, inner, path)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| masked(masking, item, path))
                .collect(),
        ),
        Value::String(text) => Value::String(mask.mask(path, &text).unwrap_or(text)),
        other => other,
    }
}

/// Whether the field at `path` is mapped, and not as an object.
fn is_value(mappings: &Mappings, path: &str) -> bool {
    fields::lookup(mappings, path).is_some_and(|field| !matches!(field, FieldType::Object(_)))
}

/// `value`, inside the field at `path`, with every string in it masked as that field is.
fn all_masked(mask: &dyn Mask, value: Value, path: &str) -> Value {
    match value {
        Value::Object(inner) => inner
            .into_iter()
            .map(|(name, value)| (name, all_masked(mask, value, path)))
            .collect(),
        Value::Array(items) => items
            .into_iter()
            .map(|item| all_masked(mask, item, path))
            .collect(),
        Value::String(text) => Value::String(mask.mask(path, &text).unwrap_or(text)),
        other => other,
    }
}

/// What in a search `body` reads the indexed values of a field `mask` masks, or runs a script: a description for the
/// refusal, or `None` when nothing does.
#[must_use]
pub fn in_use(mask: &dyn Mask, body: &Value) -> Option<String> {
    for key in ["aggs", "aggregations"] {
        if let Some(found) = body.get(key).and_then(|aggs| fields_in(mask, aggs)) {
            return Some(format!("an aggregation on {found}"));
        }
    }
    if let Some(found) = body.get("sort").and_then(|sort| sorted_in(mask, sort)) {
        return Some(format!("a sort on {found}"));
    }
    if is_on(body.get("explain")) {
        return Some(EXPLAIN.to_owned());
    }
    if let Some(found) = shown_in(mask, body) {
        return Some(found);
    }
    if let Some(found) = body
        .get("collapse")
        .and_then(|collapse| fields_in(mask, collapse))
    {
        return Some(format!("collapsing on {found}"));
    }
    if let Some(found) = body
        .get("suggest")
        .and_then(|suggest| fields_in(mask, suggest))
    {
        return Some(format!("a suggestion on {found}"));
    }
    if let Some(found) = scored_in(mask, body) {
        return Some(format!("a score by {found}"));
    }
    for key in ["script_fields", "runtime_mappings"] {
        if body
            .get(key)
            .is_some_and(|value| value.as_object().is_none_or(|map| !map.is_empty()))
        {
            return Some(format!("[{key}]"));
        }
    }
    None
}

/// Whether a search asks for what `flag` says.
fn is_on(flag: Option<&Value>) -> bool {
    flag.is_some_and(|flag| *flag != false && *flag != "false")
}

/// The first of the hits that aggregations and `nested` queries list anywhere in `value` that are sorted on a masked field,
/// which shows its values, or explained.
fn shown_in(mask: &dyn Mask, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| {
            if ["top_hits", "top_metrics", "inner_hits"].contains(&key.as_str()) {
                // A `collapse` takes a list of them.
                let hits = inner
                    .as_array()
                    .map_or(slice::from_ref(inner), Vec::as_slice);
                let mut sorts = hits.iter().filter_map(|hits| hits.get("sort"));
                if let Some(found) = sorts.find_map(|sort| sorted_in(mask, sort)) {
                    return Some(format!("a sort of [{key}] on {found}"));
                }
                if hits.iter().any(|hits| is_on(hits.get("explain"))) {
                    return Some(EXPLAIN.to_owned());
                }
            }
            shown_in(mask, inner)
        }),
        Value::Array(items) => items.iter().find_map(|item| shown_in(mask, item)),
        _ => None,
    }
}

/// The first masked field a `field` key names in `value`, or a script anywhere in it.
fn fields_in(mask: &dyn Mask, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(key, inner)| match (key.as_str(), inner) {
                ("field", Value::String(field)) if mask.masks(field) => {
                    Some(format!("masked field [{field}]"))
                }
                ("script", _) => Some("a script".to_owned()),
                _ => fields_in(mask, inner),
            }),
        Value::Array(items) => items.iter().find_map(|item| fields_in(mask, item)),
        _ => None,
    }
}

/// The first masked field a function of a `function_score` anywhere in `value` reads.
fn scored_in(mask: &dyn Mask, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(key, inner)| match (key.as_str(), inner) {
                ("field_value_factor" | "random_score", _) => fields_in(mask, inner),
                ("gauss" | "exp" | "linear", Value::Object(_)) => sorted_in(mask, inner),
                _ => scored_in(mask, inner),
            }),
        Value::Array(items) => items.iter().find_map(|item| scored_in(mask, item)),
        _ => None,
    }
}

/// The first masked field a sort names, or a script sort.
fn sorted_in(mask: &dyn Mask, sort: &Value) -> Option<String> {
    let named = |field: &str| mask.masks(field).then(|| format!("masked field [{field}]"));
    match sort {
        Value::String(field) => named(field),
        Value::Array(items) => items.iter().find_map(|item| sorted_in(mask, item)),
        Value::Object(map) => map.keys().find_map(|field| {
            match field.as_str() {
                "_script" => Some("a script".to_owned()),
                // The distances tell where a masked place is.
                "_geo_distance" | "_geoDistance" => {
                    let places = map[field].as_object()?;
                    places.keys().find_map(|field| named(field))
                }
                _ => named(field),
            }
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
