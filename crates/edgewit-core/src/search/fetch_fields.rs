//! `fields` and `docvalue_fields` of a search body: each hit's mapped values, under `fields` (M11). Both read the
//! values of `_source` as the mappings index them, so a date shows in the requested `format` or its own, and a
//! multi-field (`message.raw`) shows its parent's value. `docvalue_fields` sorts each field's values, and refuses a
//! `text` field as OpenSearch does.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/>

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use serde_json::{Map, Value};

use crate::{
    aggs::{decimal::Decimal, render::java_double, zone::Zone},
    catalog::{IndexMeta, glob_matches},
    date_format, date_render, decimal,
    document::preview,
    error::IndexError,
    fields::{self, Indexed, SOURCE, VERSION},
    geo::shape::{self, Reading, Surface, plane::point},
    mapping::{FieldType, Mappings},
    moment::{Moment, Unit},
    ranges, restrict,
    search::{column::Num, request::SearchRequest},
    sql::rows::value_at,
    vector::read::encode,
};

use chosen::{Chosen, is_count, is_number, resolve};
pub use spec::{FieldSpec, of_object, parse};

/// The `fields` of one hit in `scope` of an index as `request` asks for them, from its id and its document as it is on
/// disk. `docvalue_fields` and `stored_fields` have the values that the mappings leave out of `_source` too (ADR 0365).
///
/// # Errors
///
/// Those of [`render`] and of [`stored::of_hit`], and `illegal_argument_exception` for `fields` of an index without
/// `_source`.
pub fn of_hit(
    (meta, scope): (&IndexMeta, &str),
    (id, kept): (&str, &[u8]),
    request: &SearchRequest,
) -> Result<Map<String, Value>, IndexError> {
    let (requested, docvalue) = (&*request.fields, &*request.docvalue_fields);
    let names = &*request.stored_fields;
    if requested.is_empty() && docvalue.is_empty() && names.is_empty() {
        return Ok(Map::new());
    }
    let seen = &meta.mappings.source;
    if !(seen.enabled || requested.is_empty()) {
        return Err(IndexError::illegal_argument(format!(
            "Unable to retrieve the requested [fields] since _source is disabled in the mappings for index [{}]",
            meta.name
        )));
    }
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let of = (&meta.mappings, scope);
    let whole = text(&restrict::source(meta, kept));
    if seen.is_whole() && names.is_empty() {
        return render(of, (id, &whole), requested, docvalue);
    }
    // As OpenSearch fetches them: the values of `docvalue_fields` follow the stored ones, and `fields` replaces both.
    let mut shown = stored::of_hit((meta, scope), (id, kept), names)?;
    for (name, values) in render(of, (id, &whole), &[], docvalue)? {
        match (shown.get_mut(&name), values) {
            (Some(Value::Array(before)), Value::Array(values)) => before.extend(values),
            (_, values) => {
                shown.insert(name, values);
            }
        }
    }
    let source = text(&restrict::shown(meta, kept));
    shown.extend(render(of, (id, &source), requested, &[])?);
    Ok(shown)
}

/// The `fields` of one hit, from its id and its `_source` text; empty when nothing matched. It is an object at `scope`, or
/// a document when that is empty, whose doc values are its own.
///
/// # Errors
///
/// `illegal_argument_exception` for a `docvalue_fields` entry naming a `text` field, or a `format` on a field that
/// is not a date.
fn render(
    (mappings, scope): (&Mappings, &str),
    (id, source): (&str, &str),
    requested: &[FieldSpec],
    docvalue: &[FieldSpec],
) -> Result<Map<String, Value>, IndexError> {
    let wanted = resolve(mappings, requested, false)?;
    let mut sorted = resolve(mappings, docvalue, true)?;
    sorted.retain(|chosen| mappings.holds(scope, &chosen.path));
    if wanted.is_empty() && sorted.is_empty() {
        return Ok(Map::new());
    }
    let by_field = |values: Vec<(String, Indexed)>| {
        let mut out: BTreeMap<String, Vec<Indexed>> = BTreeMap::new();
        for (path, value) in values {
            out.entry(path).or_default().push(value);
        }
        out
    };
    // OpenSearch reads `fields` from `_source`, and leaves a field out when it skipped any value of it.
    let skipped = if wanted.is_empty() {
        Vec::new()
    } else {
        fields::ignored(mappings, source)
    };
    let mut out = Map::new();
    // As OpenSearch fetches them: doc values first, then `fields`, which replaces a field both name.
    for (docvalues, chosen) in [(true, sorted), (false, wanted)] {
        if chosen.is_empty() {
            continue;
        }
        let values = by_field(if docvalues {
            fields::extract(mappings, id, source)
        } else {
            fields::of_source(mappings, source)
        });
        // The values of a field that `docvalue_fields` names twice follow each other.
        let mut named: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for Chosen {
            path,
            field,
            format,
        } in chosen
        {
            let target = &*mappings.target(&path);
            if !docvalues && skipped.iter().any(|skipped| skipped == target) {
                continue;
            }
            let of = (field, format.as_deref());
            if let Some(shown) = given(mappings, source, target, of, docvalues)? {
                if !shown.is_empty() {
                    named.entry(path).or_default().extend(shown);
                }
                continue;
            }
            let Some(found) = values.get(target) else {
                continue;
            };
            let mut found = found.clone();
            if docvalues {
                found = with_words(found);
                if found.is_empty() {
                    continue;
                }
                found.sort_by(|a, b| {
                    key(a)
                        .partial_cmp(&key(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                if let FieldType::Binary(_) = field {
                    found.sort_by_cached_key(bytes);
                }
                if matches!(
                    field,
                    FieldType::Keyword | FieldType::Ip | FieldType::Binary(_)
                ) {
                    found.dedup();
                }
            }
            let pattern = format
                .as_deref()
                .filter(|_| docvalues && is_number(field) || is_count(mappings, target));
            let pattern = pattern.map(Decimal::parse).transpose()?;
            let shown = found.iter().map(|value| {
                if let Some(pattern) = &pattern {
                    return in_pattern(pattern, value);
                }
                match (field, value) {
                    (FieldType::GeoPoint, Indexed::Keyword(text)) => {
                        geo(text, format.as_deref(), docvalues)
                    }
                    (_, Indexed::Half(number)) if docvalues => {
                        decimal::half(*number).map_or(Value::Null, Value::from)
                    }
                    (FieldType::Float, Indexed::Double(number)) if docvalues => {
                        Value::from(*number)
                    }
                    (FieldType::ScaledFloat(factor), Indexed::Double(number)) if !docvalues => {
                        Value::from(factor.shown(*number))
                    }
                    _ => show(field, format.as_deref(), value),
                }
            });
            named.entry(path).or_default().extend(shown);
        }
        out.extend(named.into_iter().map(|(path, shown)| (path, shown.into())));
    }
    Ok(out)
}

/// The metadata fields among those that `docvalue` names, which no mapping has, out of `metadata`: each with its value.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for one that has no doc values, and for a `format`.
pub fn metadata(
    docvalue: &[FieldSpec],
    metadata: &[(&str, Value); 3],
) -> Result<Map<String, Value>, IndexError> {
    let mut out = Map::new();
    let named = |spec: &&FieldSpec| spec.field.starts_with('_') && spec.field != "_all";
    for spec in docvalue.iter().filter(named) {
        for name in [VERSION, SOURCE] {
            if glob_matches(&spec.field, name) {
                return Err(fields::no_fielddata(name, name));
            }
        }
        for (name, value) in metadata {
            if !glob_matches(&spec.field, name) || out.contains_key(*name) {
                continue;
            }
            if spec.format.is_some() {
                return Err(IndexError::illegal_argument(format!(
                    "Field [{name}] of type [{name}] does not support custom formats"
                )));
            }
            out.insert((*name).to_owned(), Value::Array(vec![value.clone()]));
        }
    }
    Ok(out)
}

/// The values of the `field` at `target`, which is no alias, that are shown from the document itself and not
/// from what is indexed; `None` for another type.
fn given(
    mappings: &Mappings,
    source: &str,
    target: &str,
    (field, format): (&FieldType, Option<&str>),
    docvalues: bool,
) -> Result<Option<Vec<Value>>, IndexError> {
    if !docvalues && mappings.join_at(target).is_some() {
        return Ok(Some(as_given(mappings, source, target)));
    }
    if mappings.flat(target) == Some(target) {
        let values = as_given(mappings, source, target);
        let values = values.iter().filter(|value| !value.is_null());
        return Ok(Some(values.map(|value| preview(value).into()).collect()));
    }
    Ok(match field {
        FieldType::Completion(_) => Some(as_given(mappings, source, target)),
        FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::Knn(_)
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator
            if !docvalues =>
        {
            Some(as_given(mappings, source, target))
        }
        FieldType::Range(ends) => {
            let show = |value: &Indexed| show(ends, format, value);
            let values = as_given(mappings, source, target);
            let values = values.iter();
            Some(
                values
                    .filter_map(|value| ranges::shown(ends, value, &show))
                    .collect(),
            )
        }
        FieldType::GeoShape(field) => {
            let how = field.reading(Surface::Globe);
            Some(shapes(mappings, source, target, (how, format))?)
        }
        FieldType::XyShape(field) => {
            let how = field.reading(Surface::Plane);
            Some(shapes(mappings, source, target, (how, format))?)
        }
        FieldType::XyPoint => {
            let given = as_given(mappings, source, target);
            Some(point::shown(&given.into(), format == Some("wkt")))
        }
        _ => None,
    })
}

/// `values` with their words for the texts, which are the values of a `text` field with `fielddata`.
fn with_words(values: Vec<Indexed>) -> Vec<Indexed> {
    let words = values.into_iter().flat_map(|value| match value {
        Indexed::Text(text, analyzer) => {
            let words = analyzer.analyze(&text).into_iter();
            words.map(|word| Indexed::Keyword(word.text)).collect()
        }
        value => vec![value],
    });
    words.collect()
}

/// The bytes of a `binary` field's value, whose order is not that of their Base64.
fn bytes(value: &Indexed) -> Option<Vec<u8>> {
    match value {
        Indexed::Keyword(text) => STANDARD_NO_PAD.decode(text).ok(),
        _ => None,
    }
}

/// The values of the `completion`, `binary` or `knn_vector` field at `path` as the document has them, those of the field
/// that it is a multi-field of
/// included.
fn as_given(mappings: &Mappings, source: &str, path: &str) -> Vec<Value> {
    let source = serde_json::from_str(source).unwrap_or(Value::Null);
    match value_at(&source, fields::source_path(mappings, path)) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(value) => vec![value.clone()],
    }
}

/// The shapes of the field at `path`, in the format asked for.
fn shapes(
    mappings: &Mappings,
    source: &str,
    path: &str,
    (how, format): (Reading, Option<&str>),
) -> Result<Vec<Value>, IndexError> {
    let given = as_given(mappings, source, path);
    let given = given.iter().filter(|value| !value.is_null());
    given
        .map(|value| shape::shown(value, format, how))
        .collect()
}

/// OpenSearch reads the pattern for an `unsigned_long`, and shows the number without it.
fn in_pattern(pattern: &Decimal, value: &Indexed) -> Value {
    match value {
        Indexed::Long(number) => pattern.show_whole(*number).into(),
        Indexed::Double(number) => pattern.show(*number).into(),
        Indexed::Half(number) => decimal::half(*number)
            .map(|number| pattern.show(number))
            .into(),
        Indexed::Unsigned(number) => Value::from(*number),
        _ => Value::Null,
    }
}

/// A value's sort key in doc values: numbers, dates and booleans by value, text by its bytes.
fn key(value: &Indexed) -> (f64, String) {
    match value {
        Indexed::Long(number) | Indexed::Date(number) => {
            (crate::aggs::values::to_f64(*number), String::new())
        }
        // An `f64` does not hold them all: the milliseconds first, and then the digits past them.
        Indexed::Nanos(number) => {
            let Moment { millis, nanos } = Unit::Nanos.moment(*number);
            (crate::aggs::values::to_f64(millis), format!("{nanos:06}"))
        }
        Indexed::Unsigned(number) => (Num::of(*number).as_f64(), String::new()),
        Indexed::Double(number) => (*number, String::new()),
        Indexed::Half(number) => (f64::from(*number), String::new()),
        Indexed::Bool(flag) => (if *flag { 1.0 } else { 0.0 }, String::new()),
        Indexed::Keyword(text) | Indexed::Column(text) | Indexed::Text(text, _) => {
            (0.0, text.clone())
        }
        Indexed::Version(version) => (0.0, version.key()),
        Indexed::Shape(_) | Indexed::Range(_) | Indexed::Vector { .. } | Indexed::Object(_) => {
            (0.0, String::new())
        }
    }
}

/// A `geo_point` as OpenSearch shows it: `lat, lon` text among doc values, `GeoJSON` or `wkt` among `fields`.
fn geo(indexed: &str, format: Option<&str>, docvalues: bool) -> Value {
    match crate::geo::Point::from_indexed(indexed) {
        Some(point) if docvalues => {
            let point = point.stored();
            let [lat, lon] = [point.lat, point.lon].map(java_double);
            format!("{lat}, {lon}").into()
        }
        Some(point) if format == Some("wkt") => {
            let [lat, lon] = [point.lat, point.lon].map(java_double);
            format!("POINT ({lon} {lat})").into()
        }
        Some(point) => point.geojson(),
        None => Value::Null,
    }
}

/// `number` with the digits an `f32` needs.
fn shortest(number: f32) -> Value {
    let digits = number.to_string().parse::<f64>();
    digits.map_or(Value::Null, Value::from)
}

/// A value as OpenSearch shows it: a `float` with `f32` digits, a date as text in `format` or its own.
fn show(field: &FieldType, format: Option<&str>, value: &Indexed) -> Value {
    match value {
        Indexed::Keyword(text) if matches!(field, FieldType::Ip) => {
            crate::ip::decode(text).map_or(Value::Null, Value::String)
        }
        // Shown as given, before this.
        Indexed::Shape(_) | Indexed::Range(_) | Indexed::Object(_) => Value::Null,
        Indexed::Keyword(text) | Indexed::Column(text) | Indexed::Text(text, _) => {
            Value::String(text.clone())
        }
        Indexed::Version(version) => version.key().into(),
        Indexed::Vector {
            data_type, vector, ..
        } => encode(*data_type, vector).into(),
        Indexed::Long(number) => Value::from(*number),
        Indexed::Unsigned(number) => Value::from(*number),
        Indexed::Double(number) if matches!(field, FieldType::Float) => {
            shortest(number.to_string().parse().unwrap_or(f32::MAX))
        }
        Indexed::Half(number) => shortest(*number),
        Indexed::Double(number) => Value::from(*number),
        Indexed::Bool(flag) => Value::Bool(*flag),
        Indexed::Date(millis) => Value::String(date_render::render(
            &date_format::for_field(format, fields::date_format(field)),
            *millis,
        )),
        Indexed::Nanos(nanos) => Value::String(date_render::render_moment(
            &date_format::for_field(format, fields::date_format(field)),
            Unit::Nanos.moment(*nanos),
            &Zone::UTC,
        )),
    }
}

mod chosen;
mod spec;
pub mod stored;

#[cfg(test)]
mod tests;
