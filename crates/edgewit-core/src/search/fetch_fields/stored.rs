//! `stored_fields`: the values of the fields whose mapping has `store: true`, as OpenSearch keeps them beside `_source`.
//! Edgewit reads them from the document it keeps (ADR 0367).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/#using-stored_fields>

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{as_given, shortest, show};
use crate::{
    aggs::render::java_double,
    catalog::{IndexMeta, glob_matches},
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    geo::{Point, shape::plane::point},
    mapping::{FieldType, KnnField, Mappings},
    ranges, restrict,
    search::request::SearchRequest,
    vector::DataType,
};

/// The types that take `store: true` and keep nothing for it.
const KEPT_NOWHERE: [&str; 6] = [
    "completion",
    "geo_shape",
    "rank_feature",
    "rank_features",
    "wildcard",
    "xy_shape",
];

/// Refuses `stored_fields: _none_` beside what reads the stored `_source`.
///
/// # Errors
///
/// OpenSearch's `search_exception` on the index `first`.
pub fn check(first: &str, request: &SearchRequest) -> Result<(), IndexError> {
    let why = if !request.hit_meta.no_stored_fields {
        return Ok(());
    } else if request.source.enabled {
        "[stored_fields] cannot be disabled if [_source] is requested"
    } else if !request.fields.is_empty() {
        "[stored_fields] cannot be disabled when using the [fields] option"
    } else {
        return Ok(());
    };
    Err(IndexError::of(ErrorKind::SearchException, why).on_shard(first))
}

/// The stored fields among `names`, patterns and aliases included, of one hit in `scope` of an index: of the object at
/// that path, or of the document when it is empty. `kept` is the document as it is on disk.
///
/// # Errors
///
/// `illegal_argument_exception` for a name of an object.
pub fn of_hit(
    (meta, scope): (&IndexMeta, &str),
    (id, kept): (&str, &[u8]),
    names: &[String],
) -> Result<Map<String, Value>, IndexError> {
    let mappings = &meta.mappings;
    let mut wanted = Vec::new();
    for name in names {
        check_leaf(mappings, name)?;
        let leaves = fields::leaves(mappings).into_iter();
        wanted.extend(leaves.filter(|leaf| glob_matches(name, leaf)));
    }
    let source = restrict::source(meta, kept);
    let source = String::from_utf8_lossy(&source);
    Ok(values((mappings, scope), (id, &source), wanted))
}

/// The stored fields among `names` of a document that is read by its id, where only a field's own name asks for it.
/// `source` has the whole document, without what the reader may not see.
///
/// # Errors
///
/// Those of [`of_hit`].
pub fn of_document(
    mappings: &Mappings,
    (id, source): (&str, &str),
    names: &[String],
) -> Result<Map<String, Value>, IndexError> {
    for name in names {
        check_leaf(mappings, name)?;
    }
    let is_own = |name: &&String| mappings.target(name) == name.as_str();
    let wanted = names.iter().filter(is_own).cloned().collect();
    Ok(values((mappings, ""), (id, source), wanted))
}

fn check_leaf(mappings: &Mappings, name: &str) -> Result<(), IndexError> {
    if let Some(FieldType::Object(_)) = fields::whole(&mappings.properties, name) {
        let why = format!("field [{name}] isn't a leaf field");
        return Err(IndexError::illegal_argument(why));
    }
    Ok(())
}

/// The values of those of the fields `wanted` that are stored, under the names in it.
fn values(
    (mappings, scope): (&Mappings, &str),
    (id, source): (&str, &str),
    mut wanted: Vec<String>,
) -> Map<String, Value> {
    wanted.retain(|name| {
        let target = mappings.target(name);
        is_stored(mappings, &target) && mappings.holds(scope, &target)
    });
    if wanted.is_empty() {
        return Map::new();
    }
    let mut found: BTreeMap<String, Vec<Indexed>> = BTreeMap::new();
    for (path, value) in fields::extract(mappings, id, source) {
        found.entry(path).or_default().push(value);
    }
    let mut out = Map::new();
    for name in wanted {
        let target = &*mappings.target(&name);
        let Some(field) = fields::lookup(mappings, target) else {
            continue;
        };
        let given = || {
            let mut given = as_given(mappings, source, target);
            given.retain(|value| !value.is_null());
            given
        };
        let shown: Vec<Value> = match field {
            FieldType::Binary(_) => given(),
            FieldType::Range(of) => {
                let texts = given().into_iter();
                texts
                    .filter_map(|value| ranges::stored(of, &value).map(Value::from))
                    .collect()
            }
            FieldType::XyPoint => point::stored(&given().into()),
            FieldType::Knn(vector) if found.contains_key(target) => {
                let numbers = given().into_iter();
                vec![numbers.map(|number| component(vector, number)).collect()]
            }
            _ => {
                let values = found.get(target).into_iter().flatten();
                values.map(|value| stored(field, value)).collect()
            }
        };
        if !shown.is_empty() {
            out.insert(name, shown.into());
        }
    }
    out
}

/// Whether OpenSearch keeps the values of the field at `path`, which is no alias, for `stored_fields`.
fn is_stored(mappings: &Mappings, path: &str) -> bool {
    fields::lookup(mappings, path).is_some_and(|field| {
        // The options of a `binary` field have its `store` as `index`.
        let param = if let FieldType::Binary(_) = field {
            "index"
        } else {
            "store"
        };
        let options = mappings.options.get(path);
        let asks = options.and_then(|options| options.get(param)) == Some(&Value::Bool(true));
        asks && !KEPT_NOWHERE.contains(&fields::mapped_name(mappings, path, field))
    })
}

/// A `number` of a vector of `field` as OpenSearch keeps it: a whole one stays one only among bytes and bits.
fn component(field: &KnnField, number: Value) -> Value {
    if matches!(field.data_type(), DataType::Byte | DataType::Binary) {
        return number;
    }
    shortest(number.to_string().parse().unwrap_or(f32::MAX))
}

/// A kept value as OpenSearch shows it: a point as `lat, lon`, a number of a `scaled_float` as its factor cuts it.
fn stored(field: &FieldType, value: &Indexed) -> Value {
    match (field, value) {
        (FieldType::GeoPoint, Indexed::Keyword(text)) => {
            Point::from_indexed(text).map_or(Value::Null, |point| {
                let [lat, lon] = [point.lat, point.lon].map(java_double);
                format!("{lat}, {lon}").into()
            })
        }
        (_, Indexed::Version(version)) => version.shown().into(),
        (FieldType::ScaledFloat(factor), Indexed::Double(number)) => {
            Value::from(factor.shown(*number))
        }
        _ => show(field, None, value),
    }
}

#[cfg(test)]
mod tests;
