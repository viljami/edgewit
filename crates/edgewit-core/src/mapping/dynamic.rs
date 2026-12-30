//! `dynamic: true` (spec §4, ADR 0026): the fields a document adds to the mappings, with the types OpenSearch's
//! dynamic mapping gives them, tuned by `date_detection`, `dynamic_date_formats` and `numeric_detection` (ADR 0077)
//! and by dynamic templates (ADR 0078). The new fields are written as a mapping body and read back with
//! [`MappingUpdate::parse`], so a template's mapping is checked as a mapping given by hand is.
//! <https://docs.opensearch.org/3.10/mappings/#dynamic-mapping>

use serde_json::{Map, Value, json};

use super::{
    Dynamic, FieldType, MappingUpdate, Mappings, Options, Properties, nesting::NESTED,
    types::UNSUPPORTED_OPENSEARCH_TYPES, wildcard,
};
use crate::{date_format, document::spread, error::IndexError, fields, java_number};

/// The dynamic date format a detected `date` gets no `format` for: OpenSearch shows it as a plain `date`.
const PLAIN_DATE: &str = "strict_date_optional_time";

/// A JSON object: one field's mapping, or the fields of an object by name.
type Object = Map<String, Value>;

impl Mappings {
    /// The fields `document` would add where `dynamic` is `true` or a template maps them (at the root or on an
    /// object), or `None` when it adds none. A value of a field that exists is left to [`crate::document::check`].
    ///
    /// # Errors
    ///
    /// Those of [`MappingUpdate::parse`], for a dynamic template whose mapping is not a valid field, and those of
    /// [`spread::check`].
    pub fn dynamic_fields(&self, document: &Object) -> Result<Option<MappingUpdate>, IndexError> {
        if !self.may_add_fields() {
            return Ok(None);
        }
        let mut added = Object::new();
        let mut walk = Walk {
            mappings: self,
            error: None,
        };
        spread::check(self, document)?;
        let document = self.with_copies(document);
        walk.object(&self.properties, "", self.dynamic, &mut added, &document);
        if let Some(error) = walk.error {
            return Err(error);
        }
        if added.is_empty() {
            return Ok(None);
        }
        MappingUpdate::parse(&json!({ "properties": added })).map(Some)
    }
}

/// A walk of one document against the mappings.
struct Walk<'a> {
    mappings: &'a Mappings,
    /// A dynamic template's type that does not exist, refused with OpenSearch's message.
    error: Option<IndexError>,
}

impl Walk<'_> {
    /// Adds to `added` the new fields of `object` at `path`, whose mapped fields are `existing` and whose new fields
    /// `dynamic` rules.
    fn object(
        &mut self,
        existing: &Properties,
        path: &str,
        dynamic: Dynamic,
        added: &mut Object,
        object: &Object,
    ) {
        for (key, value) in object {
            // The document is refused for what it has in a derived field.
            if path.is_empty() && self.mappings.derives(key) {
                continue;
            }
            self.field(existing, path, dynamic, added, key, value);
        }
    }

    /// One `key` of the object at `path`; a dotted key is a path of objects, as OpenSearch reads `{"a.b": 1}`.
    fn field(
        &mut self,
        existing: &Properties,
        path: &str,
        dynamic: Dynamic,
        added: &mut Object,
        key: &str,
        value: &Value,
    ) {
        if let Some((head, rest)) = key.split_once('.') {
            let wrapped = Value::Object(Object::from_iter([(rest.to_owned(), value.clone())]));
            return self.field(existing, path, dynamic, added, head, &wrapped);
        }
        let full = join(path, key);
        match existing.get(key) {
            Some(FieldType::Object(inner)) if self.mappings.enabled(&full) => {
                let mut inner_added = match added.remove(key) {
                    Some(Value::Object(mut entry)) => match entry.remove("properties") {
                        Some(Value::Object(fields)) => fields,
                        _ => Object::new(),
                    },
                    _ => Object::new(),
                };
                let inner_dynamic = self.mappings.dynamic_at(&full);
                for item in objects(value) {
                    self.object(inner, &full, inner_dynamic, &mut inner_added, item);
                }
                if !inner_added.is_empty() {
                    added.insert(key.to_owned(), json!({ "properties": inner_added }));
                }
            }
            Some(_) => {}
            // The document is refused for it.
            None if fields::is_reserved(&full) => {}
            None => self.new_field(dynamic, &full, key, added, value),
        }
    }

    /// A field `name` at `full` that the mappings do not have. The first non-null value decides its type, as in
    /// OpenSearch; the objects of later values add their fields to it.
    fn new_field(
        &mut self,
        dynamic: Dynamic,
        full: &str,
        name: &str,
        added: &mut Object,
        value: &Value,
    ) {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                for item in items {
                    self.new_field(dynamic, full, name, added, item);
                }
            }
            _ => {
                if !added.contains_key(name) {
                    let Some(entry) = self.create(dynamic, full, name, value) else {
                        return;
                    };
                    added.insert(name.to_owned(), entry.into());
                }
                let (Value::Object(map), Some(Value::Object(entry))) = (value, added.get_mut(name))
                else {
                    return;
                };
                if !takes_fields(entry) {
                    return;
                }
                let inner_dynamic = entry
                    .get("dynamic")
                    .map(|given| {
                        given
                            .as_str()
                            .map_or_else(|| given.to_string(), str::to_owned)
                    })
                    .and_then(|given| Dynamic::named(&given))
                    .unwrap_or(dynamic);
                if let Value::Object(fields) = entry
                    .entry("properties")
                    .or_insert_with(|| Value::Object(Object::new()))
                {
                    self.object(&Properties::new(), full, inner_dynamic, fields, map);
                }
            }
        }
    }

    /// The mapping of a new field: the first dynamic template that matches it, else, under `dynamic: true`, the
    /// type OpenSearch infers; `None` when neither maps it.
    fn create(
        &mut self,
        dynamic: Dynamic,
        full: &str,
        name: &str,
        value: &Value,
    ) -> Option<Object> {
        let detection = &self.mappings.detection;
        let (kind, inferred) = infer(detection, value);
        let template = dynamic
            .maps_fields()
            .then(|| detection.template_for(full, name, kind))
            .flatten();
        let Some(template) = template else {
            return (dynamic == Dynamic::True).then_some(inferred);
        };
        let mut mapping = template.mapping_for(name, dynamic_type(kind));
        // A date template without a `format` keeps the one detection found, as in OpenSearch.
        if kind == "date"
            && mapping.get("type") == Some(&json!("date"))
            && !mapping.contains_key("format")
        {
            for key in ["format", "print_format"] {
                if let Some(given) = inferred.get(key) {
                    mapping.insert(key.to_owned(), given.clone());
                }
            }
        }
        if let Some(kind) = mapping.get("type").and_then(Value::as_str)
            && !known_type(kind)
        {
            self.error.get_or_insert_with(|| {
                IndexError::mapper_parsing(format!(
                    "failed to find type parsed [{kind}] for [{name}]"
                ))
            });
        }
        Some(mapping)
    }
}

/// Whether `kind` is a type OpenSearch has: one Edgewit maps, or one it refuses with its own message.
fn known_type(kind: &str) -> bool {
    kind == NESTED
        || FieldType::named(kind).is_some()
        || wildcard::mark(&mut Options::default(), "", kind).is_some()
        || UNSUPPORTED_OPENSEARCH_TYPES.contains(&kind)
}

/// Whether a new field's mapping is an object that maps the fields of its values.
fn takes_fields(entry: &Object) -> bool {
    matches!(
        entry.get("type").and_then(Value::as_str),
        None | Some("object" | "nested")
    ) && entry.get("enabled") != Some(&Value::Bool(false))
}

/// `path` and `key` joined with a dot.
pub(super) fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// The objects a value holds: itself, or the objects of an array.
fn objects(value: &Value) -> Vec<&Object> {
    match value {
        Value::Object(map) => vec![map],
        Value::Array(items) => items.iter().flat_map(objects).collect(),
        _ => Vec::new(),
    }
}

/// The type `match_mapping_type` names (`object`, `string`, `long`, `double`, `boolean` or `date`) and the mapping
/// OpenSearch gives a new field holding `value`, which is neither null nor an array.
fn infer(detection: &super::Detection, value: &Value) -> (&'static str, Object) {
    let typed = |kind: &str| Object::from_iter([("type".to_owned(), Value::from(kind))]);
    match value {
        Value::Object(_) => ("object", typed("object")),
        Value::Bool(_) => ("boolean", typed("boolean")),
        Value::Number(number) if number.is_f64() => ("double", typed("float")),
        Value::Number(_) => ("long", typed("long")),
        Value::String(text) => string(detection, text),
        _ => ("object", Object::new()),
    }
}

/// A string's type, as OpenSearch decides it: with `numeric_detection`, a `long` or `float` when Java reads it as
/// one; else, unless it is a number, a `date` in the first of `dynamic_date_formats` that reads it (with that format
/// and, as `print_format`, its first part); else `text` with a `keyword` subfield.
fn string(detection: &super::Detection, text: &str) -> (&'static str, Object) {
    let long = java_number::parse_long(text).is_some();
    let double = java_number::parse_double(text).is_some();
    let typed = |kind: &str| Object::from_iter([("type".to_owned(), Value::from(kind))]);
    if detection.numbers() && long {
        return ("long", typed("long"));
    }
    if detection.numbers() && double {
        return ("double", typed("float"));
    }
    if !long && !double && detection.dates() {
        let value = Value::String(text.to_owned());
        if let Some(format) = detection
            .date_formats()
            .into_iter()
            .find(|format| date_format::parses(format, &value))
        {
            let mut mapping = typed("date");
            if format != PLAIN_DATE {
                let first = format.split("||").next().unwrap_or_default();
                mapping.insert("format".to_owned(), format.into());
                mapping.insert("print_format".to_owned(), first.into());
            }
            return ("date", mapping);
        }
    }
    let Value::Object(mapping) = json!({
        "type": "text",
        "fields": { "keyword": { "type": "keyword", "ignore_above": 256 } }
    }) else {
        return ("string", Object::new());
    };
    ("string", mapping)
}

/// What `{dynamic_type}` stands for: the type OpenSearch maps a detected type to.
fn dynamic_type(kind: &str) -> &str {
    match kind {
        "string" => "text",
        "double" => "float",
        other => other,
    }
}

#[cfg(test)]
mod tests;
