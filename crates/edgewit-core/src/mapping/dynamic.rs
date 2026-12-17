//! `dynamic: true` (spec §4, ADR 0026): the fields a document adds to the mappings, with the types OpenSearch's
//! default dynamic mapping gives them.
//! <https://docs.opensearch.org/3.10/field-types/#dynamic-mapping>

use serde_json::{Map, Value};

use super::{Dynamic, FieldType, MappingUpdate, Mappings, Properties, TextField};
use crate::date_format;

/// The format a string must have to be mapped as a `date` (OpenSearch's first `dynamic_date_formats` entry).
const DATE_DETECTION: &str = "strict_date_optional_time";

/// The subfield OpenSearch gives a dynamically mapped string.
const KEYWORD: &str = "keyword";

impl Mappings {
    /// The fields `document` would add under `dynamic: true`, or `None` when it adds none or the mappings are not
    /// dynamic. A value of a field that exists is left to [`crate::document::check`].
    #[must_use]
    pub fn dynamic_fields(&self, document: &Map<String, Value>) -> Option<MappingUpdate> {
        if self.dynamic != Dynamic::True {
            return None;
        }
        let mut added = Properties::new();
        object(&self.properties, &mut added, document);
        (!added.is_empty()).then_some(MappingUpdate {
            dynamic: None,
            properties: added,
        })
    }
}

/// Adds to `added` the new fields of `object`, whose mapped fields are `existing`.
fn object(existing: &Properties, added: &mut Properties, object: &Map<String, Value>) {
    for (key, value) in object {
        field(existing, added, key, value);
    }
}

/// One `key`; a dotted key is a path of objects, as OpenSearch reads `{"a.b": 1}`.
fn field(existing: &Properties, added: &mut Properties, key: &str, value: &Value) {
    if let Some((head, rest)) = key.split_once('.') {
        let mut wrapped = Map::new();
        wrapped.insert(rest.to_owned(), value.clone());
        return field(existing, added, head, &Value::Object(wrapped));
    }
    match existing.get(key) {
        Some(FieldType::Object(inner)) => {
            let mut inner_added = match added.remove(key) {
                Some(FieldType::Object(fields)) => fields,
                _ => Properties::new(),
            };
            for item in objects(value) {
                object(inner, &mut inner_added, item);
            }
            if !inner_added.is_empty() {
                added.insert(key.to_owned(), FieldType::Object(inner_added));
            }
        }
        Some(_) => {}
        None => {
            let current = added.remove(key);
            if let Some(inferred) = infer(current, value) {
                added.insert(key.to_owned(), inferred);
            }
        }
    }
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
fn infer(current: Option<FieldType>, value: &Value) -> Option<FieldType> {
    match (current, value) {
        (current, Value::Null) => current,
        (current, Value::Array(items)) => items.iter().fold(current, infer),
        (Some(FieldType::Object(mut fields)), Value::Object(map)) => {
            object(&Properties::new(), &mut fields, map);
            Some(FieldType::Object(fields))
        }
        (Some(current), _) => Some(current),
        (None, Value::Object(map)) => {
            let mut fields = Properties::new();
            object(&Properties::new(), &mut fields, map);
            Some(FieldType::Object(fields))
        }
        (None, Value::Bool(_)) => Some(FieldType::Boolean),
        (None, Value::Number(number)) if number.is_f64() => Some(FieldType::Float),
        (None, Value::Number(_)) => Some(FieldType::Long),
        (None, Value::String(text)) => Some(string(text)),
    }
}

/// A string is a `date` when it looks like one, else `text` with a `keyword` subfield.
fn string(text: &str) -> FieldType {
    if text.contains('-') && date_format::parses(DATE_DETECTION, &Value::String(text.to_owned())) {
        return FieldType::Date(None);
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
