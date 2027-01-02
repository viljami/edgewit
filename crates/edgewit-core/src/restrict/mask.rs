//! Field masking applied to a search (ADR 0040): the string values of masked fields are shown as their mask in
//! `_source` (of hits, `top_hits` and gets), and so in `fields`, `docvalue_fields` and highlights, which Edgewit reads
//! from it. What the security layer masks with is behind [`Mask`], so this crate needs no hashing.
//!
//! Aggregations, sorts, `collapse` and scripts read a keyword's indexed values, and get them masked (`Columns::masked`).
//! Queries, suggestions and the scores that `explain` tells of do not see a masked field at all. What would read the real
//! values of other fields is refused ([`in_use`]).

use std::{fmt, slice, sync::Arc};

use serde_json::{Map, Value};

use super::join;
use crate::{
    catalog::IndexMeta,
    fields,
    mapping::{FieldType, Mappings, Properties},
};

/// How the string values of some fields are masked.
pub trait Mask: fmt::Debug + Send + Sync {
    /// Whether the field at the dotted `path` is masked.
    fn masks(&self, path: &str) -> bool;

    /// Whether a field inside the object at `path` may be masked.
    fn masks_in(&self, path: &str) -> bool;

    /// The masked form of `value`, a string of the field at `path`, or `None` when the field is not masked.
    fn mask(&self, path: &str, value: &str) -> Option<String>;
}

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
            let path = join(prefix, &name);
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

/// `mappings` without the fields that `mask` masks, for the queries of the user who sees them masked. The other fields
/// inside them stay, and so do objects.
#[must_use]
pub fn unmasked(mask: &dyn Mask, mappings: &Mappings) -> Mappings {
    Mappings {
        properties: unmasked_in(mask, &mappings.properties, ""),
        ..mappings.clone()
    }
}

fn unmasked_in(mask: &dyn Mask, properties: &Properties, prefix: &str) -> Properties {
    let mut kept = Properties::new();
    for (name, field) in properties {
        let path = join(prefix, name);
        let inside = |inner: &Properties| unmasked_in(mask, inner, &path);
        let field = match field {
            FieldType::Object(inner) => Some(FieldType::Object(inside(inner))),
            // Its values are found together, by any name.
            FieldType::FlatObject if mask.masks_in(&path) => None,
            field if mask.masks(&path) => {
                let fields = inside(field.fields());
                (!fields.is_empty()).then_some(FieldType::Object(fields))
            }
            field => {
                let fields = inside(field.fields());
                Some(field.clone().with_fields(fields))
            }
        };
        kept.extend(field.map(|field| (name.clone(), field)));
    }
    kept
}

/// The masks of the indices `metas`, each once.
#[must_use]
pub fn of<'a>(metas: impl Iterator<Item = &'a IndexMeta>) -> Vec<Masked> {
    let mut all: Vec<Masked> = Vec::new();
    for masks in metas.filter_map(|meta| meta.masked_fields.as_ref()) {
        if !all.contains(masks) {
            all.push(masks.clone());
        }
    }
    all
}

/// Whether aggregations, sorts and groups have the field at `path` masked: a keyword, or none of the index.
fn is_covered(mappings: &Mappings, path: &str) -> bool {
    mappings.flat(path).is_none()
        && matches!(
            fields::lookup(mappings, path),
            None | Some(FieldType::Keyword)
        )
}

/// What in a search `body` of an index with `mappings` reads the real values of a field `mask` masks: a description for the
/// refusal, or `None` when nothing does. Scripts tell so themselves. Without `mappings`, some node that searches does not
/// mask all that it reads, so everything on a masked field does.
#[must_use]
pub fn in_use(mask: &dyn Mask, mappings: Option<&Mappings>, body: &Value) -> Option<String> {
    let covered = |field: &str| mappings.is_some_and(|mappings| is_covered(mappings, field));
    let masked = |field: &str| mask.masks(field);
    let exposed = |field: &str| masked(field) && !covered(field);
    for key in ["aggs", "aggregations"] {
        let aggs = body.get(key);
        let texts = mappings.is_some();
        if let Some(found) = aggs.and_then(|aggs| aggregated_in(&exposed, aggs, texts)) {
            return Some(format!("an aggregation on {found}"));
        }
    }
    if let Some(found) = body.get("sort").and_then(|sort| sorted_in(&exposed, sort)) {
        return Some(format!("a sort on {found}"));
    }
    if let Some(found) = shown_in(&exposed, body) {
        return Some(found);
    }
    let collapse = body.get("collapse");
    if let Some(found) = collapse.and_then(|collapse| fields_in(&exposed, collapse)) {
        return Some(format!("collapsing on {found}"));
    }
    // A masked field has nothing to suggest.
    let suggest = body.get("suggest").filter(|_| mappings.is_none());
    if let Some(found) = suggest.and_then(|suggest| fields_in(&masked, suggest)) {
        return Some(format!("a suggestion on {found}"));
    }
    scored_in(&masked, body).map(|found| format!("a score by {found}"))
}

/// Whether a use of a field is one to refuse.
type IsMasked<'a> = &'a dyn Fn(&str) -> bool;

/// The first masked field whose real values one of the aggregations `aggs` reads. `significant_text` reads the document, if
/// `texts` of it are masked first.
fn aggregated_in(is_masked: IsMasked<'_>, aggs: &Value, texts: bool) -> Option<String> {
    aggs.as_object()?.values().find_map(|agg| {
        agg.as_object()?
            .iter()
            .find_map(|(kind, body)| match kind.as_str() {
                "aggs" | "aggregations" => aggregated_in(is_masked, body, texts),
                "significant_text" if texts => None,
                "meta" => None,
                _ => fields_in(is_masked, body),
            })
    })
}

/// The first of the hits that aggregations, a `collapse` and `nested` queries list anywhere in `value` that are sorted on a
/// masked field, which shows its values.
fn shown_in(is_masked: IsMasked<'_>, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| {
            if ["top_hits", "inner_hits"].contains(&key.as_str()) {
                // A `collapse` takes a list of them.
                let hits = inner
                    .as_array()
                    .map_or(slice::from_ref(inner), Vec::as_slice);
                let mut sorts = hits.iter().filter_map(|hits| hits.get("sort"));
                if let Some(found) = sorts.find_map(|sort| sorted_in(is_masked, sort)) {
                    return Some(format!("a sort of [{key}] on {found}"));
                }
            }
            shown_in(is_masked, inner)
        }),
        Value::Array(items) => items.iter().find_map(|item| shown_in(is_masked, item)),
        _ => None,
    }
}

/// The first masked field a `field` key names in `value`.
fn fields_in(is_masked: IsMasked<'_>, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| match inner {
            Value::String(field) if key == "field" => named(is_masked, field),
            _ => fields_in(is_masked, inner),
        }),
        Value::Array(items) => items.iter().find_map(|item| fields_in(is_masked, item)),
        _ => None,
    }
}

/// The first masked field a function of a `function_score` anywhere in `value` reads.
fn scored_in(is_masked: IsMasked<'_>, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(key, inner)| match (key.as_str(), inner) {
                ("field_value_factor" | "random_score", _) => fields_in(is_masked, inner),
                ("gauss" | "exp" | "linear", Value::Object(_)) => sorted_in(is_masked, inner),
                _ => scored_in(is_masked, inner),
            }),
        Value::Array(items) => items.iter().find_map(|item| scored_in(is_masked, item)),
        _ => None,
    }
}

/// How a refusal names `field`, if it is one to refuse.
fn named(is_masked: IsMasked<'_>, field: &str) -> Option<String> {
    is_masked(field).then(|| format!("masked field [{field}]"))
}

/// The first masked field a sort names.
fn sorted_in(is_masked: IsMasked<'_>, sort: &Value) -> Option<String> {
    match sort {
        Value::String(field) => named(is_masked, field),
        Value::Array(items) => items.iter().find_map(|item| sorted_in(is_masked, item)),
        Value::Object(map) => map.keys().find_map(|field| match field.as_str() {
            "_script" => None,
            // The distances tell where a masked place is.
            "_geo_distance" | "_geoDistance" => {
                let places = map[field].as_object()?;
                places.keys().find_map(|field| named(is_masked, field))
            }
            _ => named(is_masked, field),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
