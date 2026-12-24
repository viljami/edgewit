//! `fields` and `docvalue_fields` of a search body: each hit's mapped values, under `fields` (M11). Both read the
//! values of `_source` as the mappings index them, so a date shows in the requested `format` or its own, and a
//! multi-field (`message.raw`) shows its parent's value. `docvalue_fields` sorts each field's values, and refuses a
//! `text` field as OpenSearch does.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/>

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use serde_json::{Map, Value};

use crate::{
    aggs::render::java_double,
    catalog::glob_matches,
    date_format, date_render, decimal,
    document::preview,
    error::{ErrorKind, IndexError},
    fields::{self, Indexed, SOURCE, VERSION},
    geo::shape,
    json_tree::{Field, Kind},
    mapping::{FieldType, Mappings, ShapeField},
    moment::{Moment, Unit},
    ranges,
    search::column::Num,
    sql::rows::value_at,
    vector::read::encode,
};

/// One requested field or pattern, and the format its dates show in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec {
    pub field: String,
    pub format: Option<String>,
}

/// Parses `fields` or `docvalue_fields`: an array of names or patterns, or of `{"field", "format"}` objects.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for any other shape.
pub fn parse(field: &Field) -> Result<Vec<FieldSpec>, IndexError> {
    let shape = || {
        IndexError::parsing(
            format!(
                "[{}] Expected an array of field names or objects",
                field.name
            ),
            field.value.pos,
        )
    };
    let Kind::Array(items) = &field.value.kind else {
        return Err(shape());
    };
    items
        .iter()
        .map(|item| match &item.kind {
            Kind::String(name) => Ok(FieldSpec {
                field: name.clone(),
                format: None,
            }),
            Kind::Object(parts) => {
                let mut spec = FieldSpec {
                    field: String::new(),
                    format: None,
                };
                for part in parts {
                    match (part.name.as_str(), part.value.as_str()) {
                        ("field", Some(name)) => name.clone_into(&mut spec.field),
                        ("format", Some(format)) if format != "use_field_mapping" => {
                            spec.format = Some(format.to_owned());
                        }
                        ("format", Some(_)) | ("include_unmapped", None) => {}
                        _ => return Err(shape()),
                    }
                }
                if spec.field.is_empty() {
                    Err(shape())
                } else {
                    Ok(spec)
                }
            }
            _ => Err(shape()),
        })
        .collect()
}

/// The `fields` of one hit, from its id and its `_source` text; empty when nothing matched. It is an object at `scope`, or
/// a document when that is empty, whose doc values are its own.
///
/// # Errors
///
/// `illegal_argument_exception` for a `docvalue_fields` entry naming a `text` field, or a `format` on a field that
/// is not a date.
pub fn render(
    (mappings, scope): (&Mappings, &str),
    (id, source): (&str, &str),
    requested: &[FieldSpec],
    docvalue: &[FieldSpec],
) -> Result<Map<String, Value>, IndexError> {
    let wanted = resolve(mappings, requested, false)?;
    let mut sorted = resolve(mappings, docvalue, true)?;
    sorted.retain(|path, _| mappings.holds(scope, path));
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
        for (path, (field, format)) in chosen {
            let target = &*mappings.target(&path);
            if !docvalues && skipped.iter().any(|skipped| skipped == target) {
                continue;
            }
            let of = (field, format.as_deref());
            if let Some(shown) = given(mappings, source, target, of, docvalues)? {
                if !shown.is_empty() {
                    out.insert(path, Value::Array(shown));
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
            let shown = found
                .iter()
                .map(|value| match (field, value) {
                    (FieldType::GeoPoint, Indexed::Keyword(text)) => geo(text, docvalues),
                    (_, Indexed::Half(number)) if docvalues => {
                        decimal::half(*number).map_or(Value::Null, Value::from)
                    }
                    (FieldType::ScaledFloat(factor), Indexed::Double(number)) if !docvalues => {
                        Value::from(factor.shown(*number))
                    }
                    _ => show(field, format.as_deref(), value),
                })
                .collect();
            out.insert(path, Value::Array(shown));
        }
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
        | FieldType::Knn(_)
        | FieldType::RankFeatures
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
        FieldType::GeoShape(field) => Some(shapes(mappings, source, target, (field, format))?),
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
    let whole = path.rsplit_once('.').and_then(|(outer, _)| {
        let of = fields::lookup(mappings, outer)?;
        (!matches!(of, FieldType::Object(_))).then_some(outer)
    });
    let source = serde_json::from_str(source).unwrap_or(Value::Null);
    match value_at(&source, whole.unwrap_or(path)) {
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
    (field, format): (&ShapeField, Option<&str>),
) -> Result<Vec<Value>, IndexError> {
    let given = as_given(mappings, source, path);
    let given = given.iter().filter(|value| !value.is_null());
    given
        .map(|value| shape::shown(value, format, field.reading()))
        .collect()
}

type Chosen<'a> = BTreeMap<String, (&'a FieldType, Option<String>)>;

/// The mapped leaves each spec names, with their types and formats.
fn resolve<'a>(
    mappings: &'a Mappings,
    specs: &[FieldSpec],
    docvalues: bool,
) -> Result<Chosen<'a>, IndexError> {
    let mut out = Chosen::new();
    if specs.is_empty() {
        return Ok(out);
    }
    if docvalues {
        let is_named = |name| {
            specs
                .iter()
                .any(|spec| spec.field.starts_with('_') && glob_matches(&spec.field, name))
        };
        for name in fields::METADATA {
            if is_named(name) {
                fields::with_doc_values(mappings, name)?;
            }
        }
    }
    // A path inside a `flat_object` is in no mapping: only its name asks for it.
    let inside = specs
        .iter()
        .map(|spec| spec.field.clone())
        .filter(|path| mappings.flat(&mappings.target(path)).is_some());
    for leaf in fields::leaves(mappings).into_iter().chain(inside) {
        let Some(spec) = specs.iter().find(|spec| glob_matches(&spec.field, &leaf)) else {
            continue;
        };
        if !docvalues && mappings.is_join_parent(&leaf) {
            if spec.field.contains('*') {
                continue;
            }
            return Err(IndexError::of(
                ErrorKind::UnsupportedOperationException,
                "Cannot fetch values for internal field [parent].",
            ));
        }
        let found = if docvalues {
            fields::with_doc_values(mappings, &leaf)?
        } else {
            fields::lookup(mappings, &leaf)
        };
        let Some(field) = found else {
            continue;
        };
        if spec.format.is_some() && mappings.flat(&mappings.target(&leaf)).is_some() {
            return Err(IndexError::illegal_argument(format!(
                "Field [{leaf}] of type [flat_object] doesn't support formats."
            )));
        }
        if docvalues && matches!(field, FieldType::GeoShape(_) | FieldType::Range(_)) {
            return Err(IndexError::illegal_argument(format!(
                "Field [{leaf}] of type [{}] is not supported in [docvalue_fields] by Edgewit",
                field.name()
            )));
        }
        if spec.format.is_some() {
            check_format(&leaf, field, docvalues)?;
        }
        out.insert(leaf, (field, spec.format.clone()));
    }
    Ok(out)
}

/// Refuses a `format` for a `field`, found at `leaf`, that has none.
fn check_format(leaf: &str, field: &FieldType, docvalues: bool) -> Result<(), IndexError> {
    let why = match field {
        FieldType::Binary(_) | FieldType::RankFeatures | FieldType::Percolator if !docvalues => {
            " doesn't support formats.".to_owned()
        }
        FieldType::GeoShape(_) | FieldType::Binary(_) => return Ok(()),
        FieldType::RankFeature => " of type [rank_feature] doesn't support formats.".to_owned(),
        FieldType::Range(ends) if Unit::of(ends).is_some() => return Ok(()),
        field if Unit::of(field).is_some() => return Ok(()),
        field => format!(
            " of type [{}] does not support custom formats in Edgewit",
            field.name()
        ),
    };
    Err(IndexError::illegal_argument(format!("Field [{leaf}]{why}")))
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
        Indexed::Shape(_) | Indexed::Range(_) | Indexed::Vector { .. } => (0.0, String::new()),
    }
}

/// A `geo_point` as OpenSearch shows it: `lat, lon` text among doc values, `GeoJSON` among `fields`.
fn geo(indexed: &str, docvalues: bool) -> Value {
    match crate::geo::Point::from_indexed(indexed) {
        Some(point) if docvalues => {
            let point = point.stored();
            let [lat, lon] = [point.lat, point.lon].map(java_double);
            format!("{lat}, {lon}").into()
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
        Indexed::Shape(_) | Indexed::Range(_) => Value::Null,
        Indexed::Keyword(text) | Indexed::Column(text) | Indexed::Text(text, _) => {
            Value::String(text.clone())
        }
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
            0,
        )),
    }
}

#[cfg(test)]
mod tests;
