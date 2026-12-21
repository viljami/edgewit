//! What a document must be to be indexed (spec §4, ADR 0006): a JSON object whose fields the mapping allows, with
//! values of the mapped types. Errors are OpenSearch's, as the oracle records them.

use serde_json::{Map, Value};

use crate::{
    date_format,
    error::IndexError,
    java_number,
    mapping::{DEFAULT_DATE_FORMAT, Dynamic, FieldType, Mappings, Properties},
};

/// The body of an index request as a JSON object.
///
/// # Errors
///
/// OpenSearch's 400s: `parse_exception` for an empty body, `mapper_parsing_exception` ("failed to parse") for
/// anything that is not one JSON object.
pub fn parse(body: &[u8]) -> Result<Map<String, Value>, IndexError> {
    if body.is_empty() {
        return Err(IndexError::parse("request body is required"));
    }
    match serde_json::from_slice(body) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(IndexError::mapper_parsing("failed to parse")),
    }
}

/// Checks every field of document `id` against `mappings`.
///
/// # Errors
///
/// `strict_dynamic_mapping_exception` for an unmapped field under `dynamic: strict`, and `mapper_parsing_exception`
/// for a value its field type refuses.
pub fn check(
    mappings: &Mappings,
    id: &str,
    document: &Map<String, Value>,
) -> Result<(), IndexError> {
    Walk { mappings, id }.object(&mappings.properties, "", document)
}

struct Walk<'a> {
    mappings: &'a Mappings,
    id: &'a str,
}

impl Walk<'_> {
    /// The fields of an object whose mapped fields are `properties`, at `path` (empty for the root).
    fn object(
        &self,
        properties: &Properties,
        path: &str,
        object: &Map<String, Value>,
    ) -> Result<(), IndexError> {
        for (key, value) in object {
            self.field(properties, path, key, value)?;
        }
        Ok(())
    }

    /// One `key` of an object at `path`. A dotted key walks into objects, as OpenSearch reads `{"a.b": 1}` as
    /// `{"a": {"b": 1}}`.
    fn field(
        &self,
        properties: &Properties,
        path: &str,
        key: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let (head, rest) = match key.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (key, None),
        };
        let full = join(path, head);
        let Some(field) = properties.get(head) else {
            // Under `true` and `*_allow_templates`, a field that could be mapped already was.
            return match self.mappings.dynamic_at(path) {
                dynamic @ (Dynamic::Strict | Dynamic::StrictAllowTemplates) => Err(
                    IndexError::strict_dynamic_mapping(dynamic.as_str(), head, parent(path)),
                ),
                Dynamic::False | Dynamic::True | Dynamic::FalseAllowTemplates => Ok(()),
            };
        };
        if !self.mappings.enabled(&full) {
            return Ok(());
        }
        match (field, rest) {
            (FieldType::Object(inner), Some(rest)) => self.field(inner, &full, rest, value),
            (_, Some(_)) => Err(IndexError::mapper_parsing(format!(
                "Could not dynamically add mapping for field [{full}.{}]. Existing mapping for [{full}] must be of \
                 type object but found [{}].",
                rest.unwrap_or_default(),
                field.name()
            ))),
            (FieldType::Object(inner), None) => self.object_value(inner, &full, head, value),
            (leaf, None) => self.leaf(leaf, &full, value),
        }
    }

    fn object_value(
        &self,
        properties: &Properties,
        full: &str,
        name: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        match value {
            Value::Null => Ok(()),
            Value::Object(object) => self.object(properties, full, object),
            Value::Array(items) => items
                .iter()
                .try_for_each(|item| self.object_value(properties, full, name, item)),
            _ => Err(IndexError::mapper_parsing(format!(
                "object mapping for [{full}] tried to parse field [{name}] as object, but found a concrete value"
            ))),
        }
    }

    fn leaf(&self, field: &FieldType, full: &str, value: &Value) -> Result<(), IndexError> {
        if matches!(field, FieldType::GeoPoint) && !value.is_null() && !value.is_array()
            || crate::fields::is_coordinates(field, value)
        {
            return geo_point(full, value);
        }
        match value {
            Value::Null => Ok(()),
            Value::Array(items) => items
                .iter()
                .try_for_each(|item| self.leaf(field, full, item)),
            _ if fits(field, value) => match field {
                FieldType::Text(text) => text
                    .fields
                    .iter()
                    .try_for_each(|(name, sub)| self.leaf(sub, &join(full, name), value)),
                _ => Ok(()),
            },
            _ => Err(IndexError::mapper_parsing(format!(
                "failed to parse field [{full}] of type [{}] in document with id '{}'. Preview of field's value: \
                 '{}'",
                field.name(),
                self.id,
                preview(value)
            ))),
        }
    }
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

/// The name OpenSearch gives the object a field is introduced in.
fn parent(path: &str) -> &str {
    if path.is_empty() { "_doc" } else { path }
}

/// Checks one `geo_point`, with OpenSearch's error and its cause.
fn geo_point(full: &str, value: &Value) -> Result<(), IndexError> {
    let error = IndexError::mapper_parsing(format!(
        "failed to parse field [{full}] of type [geo_point]"
    ));
    match crate::geo::parse(value, full) {
        Ok(_) => Ok(()),
        // OpenSearch's root cause is the parse error; a coordinate out of range is a plain Java exception, which
        // never becomes the root cause, so the mapper error stands alone.
        Err(crate::geo::Refusal::Malformed(cause)) => Err(IndexError {
            detail: Some(Box::new(crate::error::Detail {
                cause: Some(IndexError::parse(cause)),
                ..crate::error::Detail::default()
            })),
            ..error
        }),
        Err(crate::geo::Refusal::OutOfRange(_)) => Err(error),
    }
}

/// Whether one value (not null, not an array) fits `field`, with OpenSearch's coercions: numbers and booleans in
/// strings, fractions truncated for integer types.
fn fits(field: &FieldType, value: &Value) -> bool {
    match field {
        FieldType::Keyword | FieldType::Text(_) => !value.is_object(),
        FieldType::Long => integer(value, i64::MIN.into(), i64::MAX.into()),
        FieldType::Integer => integer(value, i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => integer(value, i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => integer(value, i8::MIN.into(), i8::MAX.into()),
        FieldType::Double => float(value, f64::MAX),
        FieldType::Float => float(value, f64::from(f32::MAX)),
        FieldType::Boolean => {
            matches!(value, Value::Bool(_)) || matches!(value.as_str(), Some("true" | "false" | ""))
        }
        FieldType::Date(format) => {
            date_format::parses(format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT), value)
        }
        FieldType::Ip => value.as_str().and_then(crate::ip::encode).is_some(),
        FieldType::GeoPoint => crate::geo::parse(value, "").is_ok(),
        FieldType::Object(_) => false,
    }
}

/// A whole number in `min..=max`, or a fraction whose whole part is, given as a JSON number or a string.
fn integer(value: &Value, min: i128, max: i128) -> bool {
    let whole = match value {
        Value::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from))
            .or_else(|| number.as_f64().and_then(truncate)),
        Value::String(text) => text
            .parse::<i128>()
            .ok()
            .or_else(|| java_number::parse_double(text).and_then(truncate)),
        _ => None,
    };
    whole.is_some_and(|whole| (min..=max).contains(&whole))
}

/// The whole part of a finite `f64` that fits an `i128`.
fn truncate(value: f64) -> Option<i128> {
    let whole = value.trunc();
    // Beyond 1.7e38 an i128 cannot hold it, and every integer type refuses it anyway.
    if !whole.is_finite() || whole.abs() >= 1.7e38 {
        return None;
    }
    format!("{whole:.0}").parse().ok()
}

/// A finite number within `±max`, given as a JSON number or a string.
fn float(value: &Value, max: f64) -> bool {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => java_number::parse_double(text),
        _ => None,
    };
    number.is_some_and(|number| number.is_finite() && number.abs() <= max)
}

/// The value as OpenSearch previews it: Java's `toString` of the parsed value (`{x=1}` for an object).
fn preview(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Object(object) => {
            let fields: Vec<String> = object
                .iter()
                .map(|(key, value)| format!("{key}={}", preview(value)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(preview).collect();
            format!("[{}]", items.join(", "))
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;
