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
    error::IndexError,
    fields::{self, Conflicts},
    mapping::{Dynamic, FieldType, Mappings, Properties, alias, flat, misfit, typing, uncoerced},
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
    spread::check(rules.mappings, document)?;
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
        single: RefCell::default(),
        paths: RefCell::default(),
        vectors: RefCell::default(),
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
    /// The fields of one value that have it, such as a `geo_shape`, in the object of the nearest `nested` field.
    single: RefCell<BTreeSet<String>>,
    /// The paths in `flat_object` fields.
    paths: RefCell<flat::Paths>,
    /// The paths of the vectors seen outside of `nested` fields.
    vectors: RefCell<Vec<String>>,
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
        if matches!(field, FieldType::GeoPoint)
            && let Some(value) = one_point(field, value)
        {
            return if self.mappings.skips_malformed(full) {
                Ok(())
            } else {
                cause::geo_point(full, value)
            };
        }
        if let FieldType::Completion(field) = field {
            return completion::check(field, full, value);
        }
        if let FieldType::Knn(field) = field {
            return self.vector(field, full, value);
        }
        if matches!(field, FieldType::RankFeatures) && !value.is_array() {
            return self.features(full, value);
        }
        if let Some(constant) = self.mappings.constant(field, full)
            && !value.is_array()
        {
            return self.constant(field, full, constant, value);
        }
        match value {
            Value::Null => Ok(()),
            Value::Array(items) => {
                let at = self.enter_array(at)?;
                items
                    .iter()
                    .try_for_each(|item| self.leaf(field, full, at, item))
            }
            _ if let Some(counter) = self.mappings.counter(field, full) => {
                match counter.count(value) {
                    Some(_) => Ok(()),
                    None => self.no_text(field, full, value),
                }
            }
            _ if matches!(field, FieldType::RankFeature) => self.feature(full, value),
            _ if let FieldType::Range(ends) = field => self.range(field, ends, full, value),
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
                FieldType::Text(text) if typing::keeps_nothing(self.mappings, full, text) => {
                    let parts = self.mappings.typed_parts(full);
                    let shown = parts.as_ref().map_or(full, typing::Parts::whole);
                    let why =
                        "it doesn't make sense to have a field that is neither indexed nor stored";
                    Err(self
                        .refusal(shown, field.name(), value)
                        .with_caused_by(IndexError::illegal_argument(why)))
                }
                FieldType::Text(text) => {
                    if let Some(value) = value.as_str() {
                        too_long::check(self.mappings, full, text, value)?;
                    }
                    self.sub_fields(&text.fields, full, at, value)
                }
                FieldType::FlatObject => self.paths.borrow_mut().add(full, value),
                _ => Ok(()),
            },
            Value::Object(_) if matches!(field, FieldType::Binary(false)) => Err(cut_short()),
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
            _ => {
                let error = self.refusal(full, field.name(), value);
                Err(match cause::of(field, value) {
                    Some(cause) => error.with_caused_by(cause),
                    None => error,
                })
            }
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

    /// Checks a `value` for the field at `full`, which is `constant` in every document.
    fn constant(
        &self,
        field: &FieldType,
        full: &str,
        constant: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        if value.is_object() {
            return self.no_text(field, full, value);
        }
        let kind = self.mappings.type_name(full, field);
        match misfit(full, constant, value) {
            Some(why) => Err(self.refusal(full, kind, value).with_caused_by(why)),
            None => Ok(()),
        }
    }

    /// The error for a `value` that has no text.
    fn no_text(&self, field: &FieldType, full: &str, value: &Value) -> Result<(), IndexError> {
        let error = self.refusal(full, self.mappings.type_name(full, field), value);
        Err(match cause::of(&FieldType::Keyword, value) {
            Some(cause) => error.with_caused_by(cause),
            None => error,
        })
    }

    /// The error for a `value` that the field at `full`, of the type `kind`, refuses.
    fn refusal(&self, full: &str, kind: &str, value: &Value) -> IndexError {
        let shown = match value.as_f64() {
            // Java has made it a `float` by then.
            Some(number)
                if ["float", "half_float", "rank_feature"].contains(&kind)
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

/// OpenSearch's error where it gives up in the middle of an object.
fn cut_short() -> IndexError {
    IndexError::mapper_parsing("failed to parse").with_caused_by(IndexError::illegal_argument(
        "Malformed content, found extra data after parsing: END_OBJECT",
    ))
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

/// What of a `geo_point` field's `value` is read as one point; `None` for a list of points and for no value. A `null` in a
/// list is one, and no point.
fn one_point<'a>(field: &FieldType, value: &'a Value) -> Option<&'a Value> {
    match value {
        Value::Null => None,
        Value::Array(items) if !fields::is_coordinates(field, value) => {
            items.iter().find(|item| item.is_null())
        }
        _ => Some(value),
    }
}

/// Whether `value` is an array with nothing in it.
fn is_empty(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(is_empty))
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

mod cause;
mod features;
mod fits;
mod level;
mod ranges;
mod shapes;
pub(crate) mod spread;
mod too_long;
mod vectors;

pub(crate) use cause::of_number_or_text as cause_of;
pub(crate) use fits::fits;
use level::Level;

#[cfg(test)]
mod tests;
