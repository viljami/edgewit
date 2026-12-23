//! What a document must be to be indexed (spec §4, ADR 0006): a JSON object whose fields the mapping allows, with
//! values of the mapped types. Errors are OpenSearch's, as the oracle records them.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeSet,
};

use serde_json::{Map, Value};

use crate::{
    analysis::params,
    catalog::IndexMeta,
    completion,
    data_stream::{Backing, check_timestamp},
    date_format,
    error::IndexError,
    fields::{self, Conflicts},
    java_number,
    mapping::{
        DEFAULT_DATE_FORMAT, Dynamic, FieldType, Mappings, Properties, alias, binary, flat,
        uncoerced,
    },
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

/// What a document is checked against: an index's mappings, and how deep and how large one document may be.
#[derive(Debug, Clone, Copy)]
pub struct Rules<'a> {
    pub mappings: &'a Mappings,
    /// The mappings before the document's own new fields. An object they have may be deeper than `depth`: indices
    /// from before the limit existed keep taking the documents they took (ADR 0109).
    pub known: &'a Mappings,
    /// `index.mapping.depth.limit`: how deep a document's objects may nest, and its arrays.
    pub depth: u64,
    /// `index.mapping.nested_objects.limit`: how many objects its `nested` fields may hold in all.
    pub nested_objects: u64,
    /// The data stream the index is a backing index of (ADR 0130).
    pub data_stream: Option<&'a Backing>,
}

impl<'a> Rules<'a> {
    /// The rules of the index `meta`. A follower index takes every document its leader took.
    #[must_use]
    pub fn of(meta: &'a IndexMeta) -> Self {
        let limits = &meta.settings.limits;
        let own = |limit| match meta.settings.follower_of {
            Some(_) => u64::MAX,
            None => limit,
        };
        Self {
            mappings: &meta.mappings,
            known: &meta.mappings,
            depth: own(limits.depth()),
            nested_objects: own(limits.nested_objects()),
            data_stream: meta.data_stream.as_ref(),
        }
    }
}

/// Checks every field of document `id` against `rules`.
///
/// # Errors
///
/// `strict_dynamic_mapping_exception` for an unmapped field under `dynamic: strict`, and `mapper_parsing_exception`
/// for a value its field type refuses, or a document that is too deep, has too many `nested` objects, or has not one
/// timestamp where a data stream needs one.
pub fn check(rules: &Rules<'_>, id: &str, document: &Map<String, Value>) -> Result<(), IndexError> {
    let copied = rules.mappings.with_copies(document);
    if let Cow::Owned(copied) = &copied
        && let Some(alias) = rules.mappings.alias_copied_to(document, copied)
    {
        return Err(alias::no_copy(alias));
    }
    let document = &*copied;
    let walk = Walk {
        mappings: rules.mappings,
        conflicts: Conflicts::of(rules.mappings, document),
        rules,
        id,
        nested: Cell::new(0),
        shapes: RefCell::default(),
        paths: RefCell::default(),
    };
    walk.object(&rules.mappings.properties, "", Level::default(), document)?;
    fields::check_contexts(rules.mappings, document)?;
    match rules.data_stream {
        Some(backing) => check_timestamp(&backing.timestamp_field, rules.mappings, document),
        None => Ok(()),
    }
}

struct Walk<'a> {
    mappings: &'a Mappings,
    /// The fields that the index leaves out, whatever is in them.
    conflicts: Conflicts,
    rules: &'a Rules<'a>,
    id: &'a str,
    /// The objects seen in `nested` fields.
    nested: Cell<u64>,
    /// The `geo_shape` fields with a shape, in the object of the nearest `nested` field.
    shapes: RefCell<BTreeSet<String>>,
    /// The paths in `flat_object` fields.
    paths: RefCell<flat::Paths>,
}

impl Walk<'_> {
    /// The fields of an object whose mapped fields are `properties`, at `path` (empty for the root).
    fn object(
        &self,
        properties: &Properties,
        path: &str,
        at: Level,
        object: &Map<String, Value>,
    ) -> Result<(), IndexError> {
        for (key, value) in object {
            self.field(properties, path, at, key, value)?;
        }
        Ok(())
    }

    /// One `key` of an object at `path`. A dotted key walks into objects, as OpenSearch reads `{"a.b": 1}` as
    /// `{"a": {"b": 1}}`.
    fn field(
        &self,
        properties: &Properties,
        path: &str,
        at: Level,
        key: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let (head, rest) = match key.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (key, None),
        };
        let full = join(path, head);
        if fields::is_reserved(&full) {
            return match rest {
                Some(rest) => Err(not_an_object(&full, rest, &full)),
                None => self.metadata(&full, value),
            };
        }
        if self.conflicts.cover(&full) {
            return Ok(());
        }
        let Some(field) = properties.get(head) else {
            // Under `true` and `*_allow_templates`, a field that could be mapped already was.
            return match self.mappings.dynamic_at(path) {
                dynamic @ (Dynamic::Strict | Dynamic::StrictAllowTemplates) => Err(
                    IndexError::strict_dynamic_mapping(dynamic.as_str(), head, parent(path)),
                ),
                Dynamic::False | Dynamic::True | Dynamic::FalseAllowTemplates => {
                    self.unmapped(value, at)
                }
            };
        };
        if !self.mappings.enabled(&full) {
            return Ok(());
        }
        match (field, rest) {
            (FieldType::Object(inner), Some(rest)) => self.field(inner, &full, at, rest, value),
            (_, Some(rest)) => Err(not_an_object(&full, rest, field.name())),
            (FieldType::Object(inner), None) => self.object_value(inner, &full, at, head, value),
            (FieldType::Alias(_), None) if is_empty(value) => Ok(()),
            (FieldType::Alias(_), None) => Err(alias::not_writable(&full)),
            (leaf, None) => self.leaf(leaf, &full, at, value),
        }
    }

    fn object_value(
        &self,
        properties: &Properties,
        full: &str,
        at: Level,
        name: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        match value {
            Value::Null => Ok(()),
            Value::Object(object) => {
                let at = self.enter_object(full, at)?;
                let check = || self.object(properties, full, at, object);
                if self.mappings.is_nested(full) {
                    self.apart(check)
                } else {
                    check()
                }
            }
            Value::Array(items) => {
                let at = self.enter_array(at)?;
                items
                    .iter()
                    .try_for_each(|item| self.object_value(properties, full, at, name, item))
            }
            _ => Err(IndexError::mapper_parsing(format!(
                "object mapping for [{full}] tried to parse field [{name}] as object, but found a concrete value"
            ))),
        }
    }

    fn leaf(
        &self,
        field: &FieldType,
        full: &str,
        at: Level,
        value: &Value,
    ) -> Result<(), IndexError> {
        if let FieldType::Multi(_) = field {
            let main = field.main();
            self.leaf(main, full, at, value)?;
            return fields::seen(main, value).map_or(Ok(()), |value| {
                self.sub_fields(field.fields(), full, at, &value)
            });
        }
        if matches!(field, FieldType::GeoPoint) && !value.is_null() && !value.is_array()
            || fields::is_coordinates(field, value)
        {
            return if self.mappings.skips_malformed(full) {
                Ok(())
            } else {
                geo_point(full, value)
            };
        }
        if let FieldType::Completion(field) = field {
            return completion::check(field, full, value);
        }
        match value {
            Value::Null => Ok(()),
            Value::Array(items) => {
                let at = self.enter_array(at)?;
                items
                    .iter()
                    .try_for_each(|item| self.leaf(field, full, at, item))
            }
            _ if let FieldType::GeoShape(field) = field => self.shape(field, full, value),
            _ if fields::is_number(field)
                && !self.mappings.coerces(full)
                && let Some(why) = uncoerced(field, value) =>
            {
                if self.mappings.skips_malformed(full) {
                    return Ok(());
                }
                Err(self
                    .refusal(full, field.name(), value)
                    .with_caused_by(IndexError::illegal_argument(why)))
            }
            Value::String(text) if text.is_empty() && fields::is_number(field) => Ok(()),
            _ if fits(field, value) => match field {
                FieldType::Text(text) => {
                    if let Some(value) = value.as_str()
                        && self.mappings.is_indexed(full)
                        && let Some(why) = text.index_analyzer().too_long(value)
                    {
                        return Err(too_long::error(full, &why));
                    }
                    self.sub_fields(&text.fields, full, at, value)
                }
                FieldType::FlatObject => self.paths.borrow_mut().add(full, value),
                _ => Ok(()),
            },
            Value::Object(_) if matches!(field, FieldType::Binary(false)) => Err(
                IndexError::mapper_parsing("failed to parse").with_caused_by(
                    IndexError::illegal_argument(
                        "Malformed content, found extra data after parsing: END_OBJECT",
                    ),
                ),
            ),
            // OpenSearch's `scaled_float` skips a bad number, and refuses an object all the same.
            Value::Object(_)
                if matches!(field, FieldType::ScaledFloat(_))
                    && self.mappings.skips_malformed(full) =>
            {
                Err(IndexError::mapper_parsing("failed to parse"))
            }
            _ if self.mappings.skips_malformed(full) => Ok(()),
            _ if matches!(field, FieldType::FlatObject) => Err(self
                .refusal(full, field.name(), value)
                .rooted_in(flat::not_an_object(full, value))),
            _ => Err(self.refusal(full, field.name(), value)),
        }
    }

    /// The multi-fields `fields` of the field at `full`, which has `value`.
    fn sub_fields(
        &self,
        fields: &Properties,
        full: &str,
        at: Level,
        value: &Value,
    ) -> Result<(), IndexError> {
        match value {
            Value::Null => Ok(()),
            Value::Array(items) => items
                .iter()
                .try_for_each(|item| self.sub_fields(fields, full, at, item)),
            _ => fields.iter().try_for_each(|(name, sub)| match sub {
                FieldType::Completion(sub) => completion::check_text(sub, &params::text(value)),
                _ => self.leaf(sub, &join(full, name), at, value),
            }),
        }
    }

    /// The error for a `value` that the field at `full`, of the type `kind`, refuses.
    fn refusal(&self, full: &str, kind: &str, value: &Value) -> IndexError {
        let shown = match value.as_f64() {
            // Java has made it a `float` by then.
            Some(number)
                if ["float", "half_float"].contains(&kind)
                    && number.abs() > f64::from(f32::MAX) =>
            {
                let sign = if number < 0.0 { "-" } else { "" };
                format!("{sign}Infinity")
            }
            _ => preview(value),
        };
        IndexError::mapper_parsing(format!(
            "failed to parse field [{full}] of type [{kind}] in document with id '{}'. Preview of field's value: '{shown}'",
            self.id,
        ))
    }

    /// A `value` given to the metadata field `name`: an error, unless the index skips what does not fit.
    fn metadata(&self, name: &str, value: &Value) -> Result<(), IndexError> {
        if self.mappings.skips.malformed {
            return Ok(());
        }
        if let Value::Array(items) = value {
            return items.iter().try_for_each(|item| self.metadata(name, item));
        }
        let cause = format!(
            "Field [{name}] is a metadata field and cannot be added inside a document. Use the index API request \
             parameters."
        );
        Err(IndexError {
            root_cause: Some(cause.clone()),
            ..self
                .refusal(name, name, value)
                .with_caused_by(IndexError::mapper_parsing(cause))
        })
    }
}

/// The error for a field `rest` under the field at `full`, whose type `kind` has none.
fn not_an_object(full: &str, rest: &str, kind: &str) -> IndexError {
    IndexError::mapper_parsing(format!(
        "Could not dynamically add mapping for field [{full}.{rest}]. Existing mapping for [{full}] must be of type \
         object but found [{kind}]."
    ))
}

pub(crate) fn join(path: &str, name: &str) -> String {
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
pub(crate) fn fits(field: &FieldType, value: &Value) -> bool {
    match field {
        FieldType::Keyword | FieldType::Text(_) | FieldType::Binary(false) => !value.is_object(),
        FieldType::Long => integer(value, i64::MIN.into(), i64::MAX.into()),
        FieldType::Integer => integer(value, i32::MIN.into(), i32::MAX.into()),
        FieldType::Short => integer(value, i16::MIN.into(), i16::MAX.into()),
        FieldType::Byte => integer(value, i8::MIN.into(), i8::MAX.into()),
        FieldType::Double | FieldType::ScaledFloat(_) => float(value, f64::MAX),
        FieldType::Float => float(value, f64::from(f32::MAX)),
        FieldType::HalfFloat | FieldType::UnsignedLong | FieldType::DateNanos(_) => {
            fields::coerce(field, value).is_some()
        }
        FieldType::Boolean => {
            matches!(value, Value::Bool(_)) || matches!(value.as_str(), Some("true" | "false" | ""))
        }
        FieldType::Date(format) => {
            date_format::parses(format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT), value)
        }
        FieldType::Ip => value.as_str().and_then(crate::ip::encode).is_some(),
        FieldType::GeoPoint => crate::geo::parse(value, "").is_ok(),
        FieldType::Binary(true) => value.as_str().and_then(binary::decode).is_some(),
        FieldType::FlatObject => value.is_object(),
        FieldType::Multi(_) => fits(field.main(), value),
        FieldType::Object(_)
        | FieldType::Completion(_)
        | FieldType::Alias(_)
        | FieldType::GeoShape(_) => false,
    }
}

/// Whether `value` is an array with nothing in it.
fn is_empty(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(is_empty))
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
pub(crate) fn preview(value: &Value) -> String {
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

mod level;
mod shapes;
mod too_long;

use level::Level;

#[cfg(test)]
mod tests;
