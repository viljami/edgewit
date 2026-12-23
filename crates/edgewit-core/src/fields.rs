//! The values of a document's mapped fields as tantivy indexes them (ADR 0008): keywords as text, integer types as
//! `i64`, `double` and `float` as `f64` (a `float` at `f32` precision, as OpenSearch stores it), booleans, and dates
//! as epoch milliseconds in an `i64`. Search reads query values through the same coercions.

use serde_json::{Map, Value};

use crate::{
    analysis::Analyzer,
    date_format,
    error::IndexError,
    java_number,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings, Properties},
};

/// One indexed value.
#[derive(Debug, Clone, PartialEq)]
pub enum Indexed {
    Keyword(String),
    Long(i64),
    Double(f64),
    Bool(bool),
    Date(i64),
    /// A `text` value and the analyzer that indexes it.
    Text(String, Analyzer),
}

/// The metadata field that holds a document's custom routing (ADR 0097), in every index: a keyword without doc values.
pub const ROUTING: &str = "_routing";

/// The mapped field at a dotted `path`, objects and multi-fields (`title.raw`) included, or [`ROUTING`].
#[must_use]
pub fn lookup<'a>(mappings: &'a Mappings, path: &str) -> Option<&'a FieldType> {
    if path == ROUTING {
        return Some(&FieldType::Keyword);
    }
    lookup_in(&mappings.properties, path)
}

/// The field at a dotted `path` under `properties`.
#[must_use]
pub fn lookup_in<'a>(mut properties: &'a Properties, path: &str) -> Option<&'a FieldType> {
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        let field = properties.get(part)?;
        if parts.peek().is_none() {
            return Some(field);
        }
        properties = match field {
            FieldType::Object(inner) => inner,
            FieldType::Text(text) => &text.fields,
            _ => return None,
        };
    }
    None
}

/// Every mapped leaf field's dotted path, multi-fields (`title.raw`) included, in name order.
#[must_use]
pub fn leaves(mappings: &Mappings) -> Vec<String> {
    leaves_of(&mappings.properties)
}

/// Every leaf field's dotted path under `properties`, as [`leaves`].
#[must_use]
pub fn leaves_of(properties: &Properties) -> Vec<String> {
    fn walk(properties: &Properties, prefix: &str, out: &mut Vec<String>) {
        for (name, field) in properties {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            match field {
                FieldType::Object(inner) => walk(inner, &path, out),
                FieldType::Text(text) => {
                    out.push(path.clone());
                    walk(&text.fields, &path, out);
                }
                _ => out.push(path),
            }
        }
    }
    let mut out = Vec::new();
    walk(properties, "", &mut out);
    out
}

/// OpenSearch's error for sorting or aggregating on a `text` field, which has no per-document values.
#[must_use]
pub fn fielddata_disabled(path: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Text fields are not optimised for operations that require per-document field data like aggregations and \
         sorting, so these operations are disabled by default. Please use a keyword field instead. Alternatively, set \
         fielddata=true on [{path}] in order to load field data by uninverting the inverted index. Note that this can \
         use significant memory."
    ))
}

/// The mapped field at `path`, for sorting, aggregating or reading its doc values.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a `text` field, and for one with `doc_values: false`.
pub fn with_doc_values<'a>(
    mappings: &'a Mappings,
    path: &str,
) -> Result<Option<&'a FieldType>, IndexError> {
    match lookup(mappings, path) {
        _ if path == ROUTING => Err(IndexError::illegal_argument(format!(
            "Fielddata is not supported on field [{ROUTING}] of type [{ROUTING}]"
        ))),
        Some(FieldType::Text(_)) => Err(fielddata_disabled(path)),
        Some(field) if !mappings.has_doc_values(path) => {
            Err(IndexError::illegal_argument(format!(
                "Can't load fielddata on [{path}] because fielddata is unsupported on fields of type [{}]. Use doc \
                 values instead.",
                field.name()
            )))
        }
        field => Ok(field),
    }
}

/// The date format of a date field: its own, or OpenSearch's default.
#[must_use]
pub fn date_format(field: &FieldType) -> &str {
    match field {
        FieldType::Date(Some(format)) => format,
        _ => DEFAULT_DATE_FORMAT,
    }
}

/// One scalar value (not null, not an array, not an object) as `field` indexes it, with OpenSearch's coercions;
/// `None` when it does not fit.
#[must_use]
pub fn coerce(field: &FieldType, value: &Value) -> Option<Indexed> {
    match field {
        FieldType::Keyword => match value {
            Value::String(text) => Some(Indexed::Keyword(text.clone())),
            Value::Number(_) | Value::Bool(_) => Some(Indexed::Keyword(value.to_string())),
            _ => None,
        },
        FieldType::Long => integer(value, i64::MIN, i64::MAX),
        FieldType::Integer => integer(value, i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => integer(value, i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => integer(value, i8::MIN.into(), i8::MAX.into()),
        FieldType::Double => float(value).map(Indexed::Double),
        FieldType::Float => single(value).map(|number| Indexed::Double(f64::from(number))),
        FieldType::Boolean => match value {
            Value::Bool(flag) => Some(Indexed::Bool(*flag)),
            Value::String(text) if text == "true" => Some(Indexed::Bool(true)),
            Value::String(text) if text == "false" || text.is_empty() => Some(Indexed::Bool(false)),
            _ => None,
        },
        FieldType::Date(_) => date_format::millis(date_format(field), value).map(Indexed::Date),
        FieldType::Ip => crate::ip::encode(value.as_str()?).map(Indexed::Keyword),
        FieldType::GeoPoint => crate::geo::parse(value, "")
            .ok()
            .map(|point| Indexed::Keyword(point.indexed())),
        FieldType::Text(text) => match value {
            Value::String(string) => Some(Indexed::Text(string.clone(), text.index_analyzer())),
            Value::Number(_) | Value::Bool(_) => {
                Some(Indexed::Text(value.to_string(), text.index_analyzer()))
            }
            _ => None,
        },
        FieldType::Object(_) => None,
    }
}

fn integer(value: &Value, min: i64, max: i64) -> Option<Indexed> {
    let whole = match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().and_then(truncate)),
        Value::String(text) => text
            .parse::<i64>()
            .ok()
            .or_else(|| java_number::parse_double(text).and_then(truncate)),
        _ => None,
    }?;
    (min..=max).contains(&whole).then_some(Indexed::Long(whole))
}

/// The whole part of `value` when an `i64` holds it.
fn truncate(value: f64) -> Option<i64> {
    let whole = value.trunc();
    if whole.is_finite() {
        format!("{whole:.0}").parse().ok()
    } else {
        None
    }
}

/// A `float` field's value: the decimal text read straight to `f32`, as OpenSearch's parser does.
fn single(value: &Value) -> Option<f32> {
    let number = match value {
        Value::Number(number) => number.to_string().parse().ok(),
        Value::String(text) => java_number::parse_float(text),
        _ => None,
    };
    number.filter(|number: &f32| number.is_finite())
}

fn float(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => java_number::parse_double(text),
        _ => None,
    }?;
    number.is_finite().then_some(number)
}

/// Whether `value` is one `geo_point` written as an array of numbers (`[lon, lat]`), not an array of points.
#[must_use]
pub fn is_coordinates(field: &FieldType, value: &Value) -> bool {
    matches!(field, FieldType::GeoPoint)
        && value
            .as_array()
            .and_then(|items| items.first())
            .is_some_and(Value::is_number)
}

/// Every mapped value of a document `source` that passed [`crate::document::check`], with its dotted path.
/// Unmapped fields (`dynamic: false`) are left out, as OpenSearch does not index them, and so are `keyword` values
/// longer than `ignore_above`.
#[must_use]
pub fn extract(mappings: &Mappings, source: &str) -> Vec<(String, Indexed)> {
    let mut out = Vec::new();
    if let Ok(Value::Object(document)) = serde_json::from_str::<Value>(source) {
        object(&mappings.properties, "", &document, &mut out);
    }
    out.retain(|(path, value)| !is_ignored(mappings, path, value));
    normalize(mappings, &mut out);
    out
}

/// Writes each `keyword` value as its field's normalizer does.
fn normalize(mappings: &Mappings, values: &mut [(String, Indexed)]) {
    for (path, value) in values {
        if let Indexed::Keyword(text) = value
            && let Some(normalizer) = mappings.normalizer(path)
        {
            *text = normalizer.normalize(text);
        }
    }
}

fn is_ignored(mappings: &Mappings, path: &str, value: &Indexed) -> bool {
    matches!(value, Indexed::Keyword(text) if mappings.ignores(path, text))
}

/// The values of [`extract`] that a shard indexes: a `text` field with `index: false` has none, and neither has a
/// `keyword` field without an index and doc values, which nothing reads. A keyword's terms are what a commit takes
/// longest to write.
#[must_use]
pub fn indexed(mappings: &Mappings, source: &str) -> Vec<(String, Indexed)> {
    let mut out = extract(mappings, source);
    out.retain(|(path, value)| is_indexed(mappings, path, value));
    out
}

fn is_indexed(mappings: &Mappings, path: &str, value: &Indexed) -> bool {
    match value {
        Indexed::Text(..) => mappings.is_indexed(path),
        Indexed::Keyword(_) => mappings.is_indexed(path) || mappings.has_doc_values(path),
        _ => true,
    }
}

/// The values of `value`, an object of the field at `path`, as [`indexed`] gives them, without those inside the
/// fields `without`.
#[must_use]
pub fn of_object(
    mappings: &Mappings,
    path: &str,
    value: &Value,
    without: &[String],
) -> Vec<(String, Indexed)> {
    let mut out = Vec::new();
    if let Some(FieldType::Object(properties)) = lookup(mappings, path) {
        objects(properties, path, value, &mut out);
    }
    let is_left_out = |path: &str| {
        without.iter().any(|field| {
            path.strip_prefix(field.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        })
    };
    out.retain(|(path, value)| {
        !is_ignored(mappings, path, value)
            && is_indexed(mappings, path, value)
            && !is_left_out(path)
    });
    normalize(mappings, &mut out);
    out
}

fn object(
    properties: &Properties,
    path: &str,
    object: &Map<String, Value>,
    out: &mut Vec<(String, Indexed)>,
) {
    for (key, value) in object {
        field(properties, path, key, value, out);
    }
}

fn field(
    properties: &Properties,
    path: &str,
    key: &str,
    value: &Value,
    out: &mut Vec<(String, Indexed)>,
) {
    let (head, rest) = match key.split_once('.') {
        Some((head, rest)) => (head, Some(rest)),
        None => (key, None),
    };
    let full = if path.is_empty() {
        head.to_owned()
    } else {
        format!("{path}.{head}")
    };
    match (properties.get(head), rest) {
        (Some(FieldType::Object(inner)), Some(rest)) => field(inner, &full, rest, value, out),
        (Some(FieldType::Object(inner)), None) => objects(inner, &full, value, out),
        (Some(leaf), None) => values(leaf, &full, value, out),
        _ => {}
    }
}

fn objects(properties: &Properties, path: &str, value: &Value, out: &mut Vec<(String, Indexed)>) {
    match value {
        Value::Object(inner) => object(properties, path, inner, out),
        Value::Array(items) => items
            .iter()
            .for_each(|item| objects(properties, path, item, out)),
        _ => {}
    }
}

fn values(field: &FieldType, path: &str, value: &Value, out: &mut Vec<(String, Indexed)>) {
    match value {
        Value::Array(items) if !is_coordinates(field, value) => {
            for item in items {
                values(field, path, item, out);
            }
        }
        Value::Null => {}
        _ => {
            if let Some(indexed) = coerce(field, value) {
                out.push((path.to_owned(), indexed));
            }
            if let FieldType::Text(text) = field {
                for (name, sub) in &text.fields {
                    values(sub, &format!("{path}.{name}"), value, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
