//! `dynamic: true` (spec §4, ADR 0026): the fields a document adds to the mappings, with the types OpenSearch's
//! dynamic mapping gives them, tuned by `date_detection`, `dynamic_date_formats` and `numeric_detection` (ADR 0077).
//! <https://docs.opensearch.org/3.10/mappings/#dynamic-mapping>

use serde_json::{Map, Value};

use super::{
    Detection, Dynamic, FieldType, MappingUpdate, Mappings, Properties, TextField, options::Options,
};
use crate::{date_format, java_number};

/// The dynamic date format a detected `date` gets no `format` for: OpenSearch shows it as a plain `date`.
const PLAIN_DATE: &str = "strict_date_optional_time";

/// The subfield OpenSearch gives a dynamically mapped string.
const KEYWORD: &str = "keyword";

/// The `ignore_above` OpenSearch gives that subfield.
const IGNORE_ABOVE: u64 = 256;

impl Mappings {
    /// The fields `document` would add where `dynamic` is `true` (at the root or on an object), or `None` when it
    /// adds none. A value of a field that exists is left to [`crate::document::check`].
    #[must_use]
    pub fn dynamic_fields(&self, document: &Map<String, Value>) -> Option<MappingUpdate> {
        if !self.may_add_fields() {
            return None;
        }
        let mut added = Properties::new();
        object(self, &self.properties, "", &mut added, document);
        let mut options = Options::new();
        new_field_options(&added, "", &mut options);
        (!added.is_empty()).then_some(MappingUpdate {
            properties: added,
            options,
            ..MappingUpdate::default()
        })
    }
}

/// Adds to `added` the new fields of `object` at `path`, whose mapped fields are `existing`.
fn object(
    mappings: &Mappings,
    existing: &Properties,
    path: &str,
    added: &mut Properties,
    object: &Map<String, Value>,
) {
    for (key, value) in object {
        field(mappings, existing, path, added, key, value);
    }
}

/// One `key` of the object at `path`; a dotted key is a path of objects, as OpenSearch reads `{"a.b": 1}`.
fn field(
    mappings: &Mappings,
    existing: &Properties,
    path: &str,
    added: &mut Properties,
    key: &str,
    value: &Value,
) {
    if let Some((head, rest)) = key.split_once('.') {
        let mut wrapped = Map::new();
        wrapped.insert(rest.to_owned(), value.clone());
        return field(
            mappings,
            existing,
            path,
            added,
            head,
            &Value::Object(wrapped),
        );
    }
    let full = if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    };
    match existing.get(key) {
        Some(FieldType::Object(inner)) if mappings.enabled(&full) => {
            let mut inner_added = match added.remove(key) {
                Some(FieldType::Object(fields)) => fields,
                _ => Properties::new(),
            };
            for item in objects(value) {
                object(mappings, inner, &full, &mut inner_added, item);
            }
            if !inner_added.is_empty() {
                added.insert(key.to_owned(), FieldType::Object(inner_added));
            }
        }
        Some(_) => {}
        None if mappings.dynamic_at(path) != Dynamic::True => {}
        None => {
            let current = added.remove(key);
            if let Some(inferred) = infer(&mappings.detection, current, value) {
                added.insert(key.to_owned(), inferred);
            }
        }
    }
}

/// The parameters OpenSearch gives the new fields in `added` under `prefix`: `ignore_above: 256` on the `keyword`
/// subfield of every string, and a detected date's `print_format`, the first of its formats.
fn new_field_options(added: &Properties, prefix: &str, options: &mut Options) {
    for (name, field) in added {
        let path = format!("{prefix}{name}");
        let (path, param, value) = match field {
            FieldType::Object(inner) => {
                new_field_options(inner, &format!("{path}."), options);
                continue;
            }
            FieldType::Text(text) if text.fields.contains_key(KEYWORD) => (
                format!("{path}.{KEYWORD}"),
                "ignore_above",
                Value::from(IGNORE_ABOVE),
            ),
            FieldType::Date(Some(format)) => (
                path,
                "print_format",
                Value::from(format.split("||").next().unwrap_or_default()),
            ),
            _ => continue,
        };
        options
            .entry(path)
            .or_default()
            .insert(param.to_owned(), value);
    }
}

/// Adds the fields of `map`, an object that is new to the mappings and so takes every field, to `fields`.
fn new_object(detection: &Detection, fields: &mut Properties, map: &Map<String, Value>) {
    let open = Mappings {
        dynamic: Dynamic::True,
        detection: detection.clone(),
        ..Mappings::default()
    };
    object(&open, &Properties::new(), "", fields, map);
}

/// The objects a value holds: itself, or the objects of an array.
fn objects(value: &Value) -> Vec<&Map<String, Value>> {
    match value {
        Value::Object(map) => vec![map],
        Value::Array(items) => items.iter().flat_map(objects).collect(),
        _ => Vec::new(),
    }
}

/// The type of a new field holding `value`, given what earlier values of the same document made of it: the first
/// non-null value decides, as in OpenSearch.
fn infer(detection: &Detection, current: Option<FieldType>, value: &Value) -> Option<FieldType> {
    match (current, value) {
        (current, Value::Null) => current,
        (current, Value::Array(items)) => items
            .iter()
            .fold(current, |current, item| infer(detection, current, item)),
        (Some(FieldType::Object(mut fields)), Value::Object(map)) => {
            new_object(detection, &mut fields, map);
            Some(FieldType::Object(fields))
        }
        (Some(current), _) => Some(current),
        (None, Value::Object(map)) => {
            let mut fields = Properties::new();
            new_object(detection, &mut fields, map);
            Some(FieldType::Object(fields))
        }
        (None, Value::Bool(_)) => Some(FieldType::Boolean),
        (None, Value::Number(number)) if number.is_f64() => Some(FieldType::Float),
        (None, Value::Number(_)) => Some(FieldType::Long),
        (None, Value::String(text)) => Some(string(detection, text)),
    }
}

/// A string's type, as OpenSearch decides it: with `numeric_detection`, a `long` or `float` when Java reads it as
/// one; else, unless it is a number, a `date` in the first of `dynamic_date_formats` that reads it; else `text` with a
/// `keyword` subfield.
fn string(detection: &Detection, text: &str) -> FieldType {
    let long = java_number::parse_long(text).is_some();
    let double = java_number::parse_double(text).is_some();
    if detection.numbers() && long {
        return FieldType::Long;
    }
    if detection.numbers() && double {
        return FieldType::Float;
    }
    if !long && !double && detection.dates() {
        let value = Value::String(text.to_owned());
        if let Some(format) = detection
            .date_formats()
            .into_iter()
            .find(|format| date_format::parses(format, &value))
        {
            return FieldType::Date((format != PLAIN_DATE).then(|| format.to_owned()));
        }
    }
    let mut fields = Properties::new();
    fields.insert(KEYWORD.to_owned(), FieldType::Keyword);
    FieldType::Text(TextField {
        fields,
        ..TextField::default()
    })
}

#[cfg(test)]
mod tests;
