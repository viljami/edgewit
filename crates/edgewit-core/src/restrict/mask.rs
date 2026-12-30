//! Field masking applied to a search (ADR 0040): the string values of masked fields are shown as their mask in
//! `_source` (of hits, `top_hits` and gets), and so in `fields`, `docvalue_fields` and highlights, which Edgewit reads
//! from it. What the security layer masks with is behind [`Mask`], so this crate needs no hashing.
//!
//! Aggregations and sorts read a keyword's indexed values, and get them masked (`Columns::masked`). Others, collapsing and
//! suggestions read the real ones: a search that uses a masked field in them, or a script, which could read any field, is
//! refused ([`in_use`]). So is `explain`, which names the words that a query found.

use std::{fmt, slice, sync::Arc};

use serde_json::{Map, Value};

use super::join;
use crate::{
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

/// The aggregations that only see a masked keyword masked.
const COVERED: [&str; 7] = [
    "terms",
    "rare_terms",
    "multi_terms",
    "composite",
    "cardinality",
    "value_count",
    "missing",
];

/// Whether aggregations and sorts have the field at `path` masked: a keyword, or none of the index.
fn is_covered(mappings: &Mappings, path: &str) -> bool {
    mappings.flat(path).is_none()
        && matches!(
            fields::lookup(mappings, path),
            None | Some(FieldType::Keyword)
        )
}

/// What in a search `body` of an index with `mappings` reads the real values of a field `mask` masks, or runs a script: a
/// description for the refusal, or `None` when nothing does. Without `mappings`, a node that searches masks no indexed
/// values, so every aggregation and sort on a masked field does.
#[must_use]
pub fn in_use(mask: &dyn Mask, mappings: Option<&Mappings>, body: &Value) -> Option<String> {
    let covered = |field: &str| mappings.is_some_and(|mappings| is_covered(mappings, field));
    let exposed = |field: &str| mask.masks(field) && !covered(field);
    for key in ["aggs", "aggregations"] {
        if let Some(found) = body
            .get(key)
            .and_then(|aggs| aggregated_in((mask, &exposed), aggs, None))
        {
            return Some(found);
        }
    }
    if let Some(found) = body.get("sort").and_then(|sort| sorted_in(&exposed, sort)) {
        return Some(format!("a sort on {found}"));
    }
    if is_on(body.get("explain")) {
        return Some(EXPLAIN.to_owned());
    }
    if let Some(found) = shown_in((mask, &exposed), body) {
        return Some(found);
    }
    if let Some(found) = body
        .get("collapse")
        .and_then(|collapse| fields_in(&|field| mask.masks(field), collapse))
    {
        return Some(format!("collapsing on {found}"));
    }
    if let Some(found) = body
        .get("suggest")
        .and_then(|suggest| fields_in(&|field| mask.masks(field), suggest))
    {
        return Some(format!("a suggestion on {found}"));
    }
    if let Some(found) = scored_in(&|field| mask.masks(field), body) {
        return Some(if found == SCRIPT {
            found
        } else {
            format!("a score by {found}")
        });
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

/// Whether a use of a field is one to refuse.
type IsMasked<'a> = &'a dyn Fn(&str) -> bool;

/// The masks, and which fields even aggregations and sorts would read as they are.
type Exposing<'a> = (&'a dyn Mask, IsMasked<'a>);

/// What in the aggregations `aggs` reads the real values of a masked field. `buckets` is the masked field that the
/// aggregation around them has a bucket for each value of.
fn aggregated_in(masking: Exposing<'_>, aggs: &Value, buckets: Option<&str>) -> Option<String> {
    let (mask, exposed) = masking;
    let masked = |field: &str| mask.masks(field);
    aggs.as_object()?.values().find_map(|agg| {
        let parts = agg.as_object()?;
        let mut buckets = buckets.map(str::to_owned);
        for (kind, body) in parts {
            // The documents of a bucket are found by its key, which is not what they have.
            if let ("top_hits", Some(found)) = (kind.as_str(), &buckets) {
                return Some(format!("[top_hits] in the buckets of {found}"));
            }
            if ["aggs", "aggregations", "meta"].contains(&kind.as_str()) {
                continue;
            }
            let is_covered = COVERED.contains(&kind.as_str());
            let refused: IsMasked<'_> = if is_covered { exposed } else { &masked };
            if let Some(found) = fields_in(refused, body) {
                return Some(format!("an aggregation on {found}"));
            }
            buckets = fields_in(&masked, body).or(buckets);
        }
        ["aggs", "aggregations"]
            .iter()
            .filter_map(|key| parts.get(*key))
            .find_map(|aggs| aggregated_in(masking, aggs, buckets.as_deref()))
    })
}

/// Whether a search asks for what `flag` says.
fn is_on(flag: Option<&Value>) -> bool {
    flag.is_some_and(|flag| *flag != false && *flag != "false")
}

/// The first of the hits that aggregations and `nested` queries list anywhere in `value` that are sorted on a masked field,
/// which shows its values, or explained.
fn shown_in(masking: Exposing<'_>, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| {
            if ["top_hits", "top_metrics", "inner_hits"].contains(&key.as_str()) {
                // A `collapse` takes a list of them.
                let hits = inner
                    .as_array()
                    .map_or(slice::from_ref(inner), Vec::as_slice);
                let mut sorts = hits.iter().filter_map(|hits| hits.get("sort"));
                let (mask, exposed) = masking;
                let found = sorts.find_map(|sort| match key.as_str() {
                    "top_hits" => sorted_in(exposed, sort),
                    _ => sorted_in(&|field| mask.masks(field), sort),
                });
                if let Some(found) = found {
                    return Some(format!("a sort of [{key}] on {found}"));
                }
                if hits.iter().any(|hits| is_on(hits.get("explain"))) {
                    return Some(EXPLAIN.to_owned());
                }
            }
            shown_in(masking, inner)
        }),
        Value::Array(items) => items.iter().find_map(|item| shown_in(masking, item)),
        _ => None,
    }
}

/// Why a script is refused: it may read any field.
const SCRIPT: &str = "a script";

/// The first masked field a `field` key names in `value`, or a script anywhere in it.
fn fields_in(is_masked: IsMasked<'_>, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(key, inner)| match (key.as_str(), inner) {
                ("field", Value::String(field)) if is_masked(field) => {
                    Some(format!("masked field [{field}]"))
                }
                ("script", _) => Some(SCRIPT.to_owned()),
                _ => fields_in(is_masked, inner),
            }),
        Value::Array(items) => items.iter().find_map(|item| fields_in(is_masked, item)),
        _ => None,
    }
}

/// The first masked field a function of a `function_score` anywhere in `value` reads, or a script, which may read any.
fn scored_in(is_masked: IsMasked<'_>, value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(key, inner)| match (key.as_str(), inner) {
                ("field_value_factor" | "random_score", _) => fields_in(is_masked, inner),
                ("gauss" | "exp" | "linear", Value::Object(_)) => sorted_in(is_masked, inner),
                ("script" | "script_score", _) if runs_script(inner) => Some(SCRIPT.to_owned()),
                ("minimum_should_match_script", _) => Some(SCRIPT.to_owned()),
                _ => scored_in(is_masked, inner),
            }),
        Value::Array(items) => items.iter().find_map(|item| scored_in(is_masked, item)),
        _ => None,
    }
}

/// Whether what a query has as `script` or `script_score` runs a script that reads fields: the `knn` ones read a vector.
fn runs_script(query: &Value) -> bool {
    match query.get("script") {
        Some(script) => script.get("lang").is_none_or(|lang| lang != "knn"),
        None => false,
    }
}

/// The first masked field a sort names, or a script sort.
fn sorted_in(is_masked: IsMasked<'_>, sort: &Value) -> Option<String> {
    let named = |field: &str| is_masked(field).then(|| format!("masked field [{field}]"));
    match sort {
        Value::String(field) => named(field),
        Value::Array(items) => items.iter().find_map(|item| sorted_in(is_masked, item)),
        Value::Object(map) => map.keys().find_map(|field| {
            match field.as_str() {
                "_script" => Some(SCRIPT.to_owned()),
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
