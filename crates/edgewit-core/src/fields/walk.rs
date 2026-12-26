//! The walk over a document that finds the values of its mapped fields.

use std::borrow::Cow;

use serde_json::{Map, Value};

use super::{
    Conflicts, Indexed, Side, coerce, is_coordinates, is_ignored, is_number, multi::seen, normalize,
};
use crate::{
    completion::contexts::Contexts,
    features,
    mapping::{FieldType, Join, Mappings, Properties, Relation, flat, uncoerced},
    ranges::{self, Skips},
    search::percolate,
};

/// What reads the values: the index, or the `fields` of a search, which show what `_source` has. Those are without
/// copies ([`Mappings::with_copies`]), and without the `null_value` of a `geo_point` or a `scaled_float`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    Index,
    Source,
}

/// What a walk over a document finds.
pub(super) struct Found<'a> {
    mappings: &'a Mappings,
    reads: Reads,
    /// The values, each with its field's dotted path.
    pub(super) values: Vec<(String, Indexed)>,
    /// The paths of the fields with a value that does not fit, once for each such value.
    malformed: Vec<String>,
    /// The paths of the `completion` fields with a blank text.
    pub(super) blank: Vec<String>,
    /// The values of `completion` fields with contexts, which may be those of other fields.
    pub(super) waiting: Vec<(String, Value)>,
    /// The fields that conflict with the mapping.
    conflicts: Conflicts,
    /// Whether the values tell where each `nested` object starts and ends.
    objects: bool,
    /// The id of the document, which the hidden fields of a `join` field have.
    id: &'a str,
}

impl<'a> Found<'a> {
    pub(super) fn nothing(mappings: &'a Mappings, reads: Reads) -> Self {
        Self {
            mappings,
            reads,
            values: Vec::new(),
            malformed: Vec::new(),
            blank: Vec::new(),
            waiting: Vec::new(),
            conflicts: Conflicts::default(),
            objects: false,
            id: "",
        }
    }

    pub(super) fn read(mappings: &'a Mappings, source: &str, reads: Reads) -> Self {
        Self::nothing(mappings, reads).reading(source)
    }

    /// What the index has of the document `id`.
    pub(super) fn indexed(mappings: &'a Mappings, id: &'a str, source: &str) -> Self {
        let mut found = Self::nothing(mappings, Reads::Index);
        found.id = id;
        found.reading(source)
    }

    /// The same, with the ends of `nested` objects.
    pub(super) fn with_objects(mappings: &'a Mappings, id: &'a str, source: &str) -> Self {
        let mut found = Self::nothing(mappings, Reads::Index);
        found.id = id;
        found.objects = mappings.has_nested();
        let nested = mappings.nested();
        let nested = nested.map(|path| (path.to_owned(), Indexed::Object(Side::Neither)));
        found.values.extend(nested);
        found.reading(source)
    }

    fn reading(self, source: &str) -> Self {
        let Ok(Value::Object(document)) = serde_json::from_str::<Value>(source) else {
            return self;
        };
        let mappings = self.mappings;
        let mut found = self.with(&document);
        found.complete(mappings);
        found
    }

    /// What `document` has, but for the texts to complete in a context.
    pub(super) fn of(mappings: &'a Mappings, document: &Map<String, Value>, reads: Reads) -> Self {
        Self::nothing(mappings, reads).with(document)
    }

    fn with(mut self, document: &Map<String, Value>) -> Self {
        let mappings = self.mappings;
        let document = match self.reads {
            Reads::Index => mappings.with_copies(document),
            Reads::Source => Cow::Borrowed(document),
        };
        object(&mappings.properties, "", &document, &mut self);
        if self.reads == Reads::Index {
            let constants = mappings.constants();
            let constants = constants
                .map(|(path, value)| (path.to_owned(), Indexed::Keyword(value.to_owned())));
            self.values.extend(constants);
        }
        self.conflicts = Conflicts::of(mappings, &document);
        self.leave_out_conflicts();
        self
    }

    fn leave_out_conflicts(&mut self) {
        let conflicts = &self.conflicts;
        self.values.retain(|(path, _)| !conflicts.cover(path));
        self.malformed.retain(|path| !conflicts.cover(path));
        self.blank.retain(|path| !conflicts.cover(path));
        self.waiting.retain(|(path, _)| !conflicts.cover(path));
    }

    /// The values that `mappings` keep, as they are indexed.
    pub(super) fn kept(mut self, mappings: &Mappings) -> Vec<(String, Indexed)> {
        self.values
            .retain(|(path, value)| !is_ignored(mappings, path, value));
        normalize(mappings, &mut self.values);
        self.values
    }

    /// Adds what the index has of a `null`.
    fn null(&mut self, field: &FieldType, path: &str) {
        let is_shown = !matches!(
            field,
            FieldType::GeoPoint | FieldType::XyPoint | FieldType::ScaledFloat(_)
        );
        if (self.reads == Reads::Index || is_shown)
            && let Some(value) = self.mappings.null_value(path)
            && let Some(indexed) = coerce(field, value)
        {
            self.values.push((path.to_owned(), indexed));
        }
    }

    /// The fields whose values were skipped, each once.
    pub(super) fn skipped(&mut self, mappings: &Mappings) -> Vec<String> {
        let mut names = std::mem::take(&mut self.malformed);
        names.retain(|path| mappings.skips_malformed(path));
        names.append(&mut self.blank);
        names.extend(std::mem::take(&mut self.conflicts).into_paths());
        names.sort_unstable();
        names.dedup();
        names
    }
}

fn object(properties: &Properties, path: &str, object: &Map<String, Value>, out: &mut Found<'_>) {
    for (key, value) in object {
        field(properties, path, key, value, out);
    }
}

fn field(properties: &Properties, path: &str, key: &str, value: &Value, out: &mut Found<'_>) {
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

pub(super) fn objects(properties: &Properties, path: &str, value: &Value, out: &mut Found<'_>) {
    match value {
        Value::Object(inner) => {
            let is_marked = out.objects && out.mappings.is_nested(path);
            let mark = |side| is_marked.then(|| (path.to_owned(), Indexed::Object(side)));
            out.values.extend(mark(Side::Start));
            object(properties, path, inner, out);
            out.values.extend(mark(Side::End));
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| objects(properties, path, item, out)),
        _ => {}
    }
}

fn values(field: &FieldType, path: &str, value: &Value, out: &mut Found<'_>) {
    if let FieldType::Multi(_) = field {
        let main = field.main();
        values(main, path, value, out);
        if let Some(value) = seen(main, value) {
            each(&value, &mut |item| sub_fields(field, path, item, out));
        }
        return;
    }
    match value {
        Value::Null => {
            out.null(field, path);
            sub_fields(field, path, value, out);
        }
        _ if let FieldType::Completion(field) = field => {
            if field.contexts.is_empty() {
                out.complete_with(field, path, value, &Contexts::new());
            } else {
                out.waiting.push((path.to_owned(), value.clone()));
            }
        }
        Value::Object(_) if matches!(field, FieldType::FlatObject) => {
            flat::walk(path, value, &mut |of, text| {
                out.values
                    .push((of.to_owned(), Indexed::Keyword(text.clone())));
                if of != path {
                    out.values.push((path.to_owned(), Indexed::Keyword(text)));
                }
            });
        }
        Value::Object(features) if matches!(field, FieldType::RankFeatures) => {
            // A query takes what is after the last dot of its field for the name.
            let named = features.iter().filter(|(name, _)| !name.contains('.'));
            for (name, value) in named {
                feature(
                    &format!("{path}.{name}"),
                    out.mappings.is_inverse(path),
                    value,
                    out,
                );
            }
        }
        Value::Object(_) if matches!(field, FieldType::Percolator) => {
            let (words, numbers) = percolate::words_of(value, out.mappings);
            let words = words.into_iter().map(Indexed::Keyword);
            let numbers = numbers.into_iter().map(Indexed::Long);
            out.values
                .extend(words.chain(numbers).map(|kept| (path.to_owned(), kept)));
        }
        // [`crate::document`] refuses what is no vector.
        _ if let FieldType::Knn(field) = field => {
            let vector = field.read(path, value).ok();
            let vector = vector.map(|vector| Indexed::Vector {
                data_type: field.data_type,
                vector,
                is_sketched: field.is_sketched(),
            });
            out.values
                .extend(vector.map(|vector| (path.to_owned(), vector)));
        }
        // One bad point leaves out those before it, as in OpenSearch, which goes on behind it.
        _ if matches!(field, FieldType::GeoPoint | FieldType::XyPoint) => {
            let mut points = Vec::new();
            let is_empty = value.as_array().is_some_and(Vec::is_empty);
            let has_none = is_empty && matches!(field, FieldType::XyPoint);
            if !read_points(field, value, &mut points) || has_none {
                out.malformed.push(path.to_owned());
            }
            let points = points.into_iter().map(|point| (path.to_owned(), point));
            out.values.extend(points);
        }
        Value::Array(items) => {
            for item in items {
                values(field, path, item, out);
            }
        }
        _ if let Some(join) = out.mappings.join_at(path) => relation(&join, value, out),
        _ => scalar(field, path, value, out),
    }
}

/// Adds the relation that `value` is, and the ids in the hidden fields of `join`.
fn relation(join: &Join<'_>, value: &Value, out: &mut Found<'_>) {
    let Some(relation) = Relation::of(value) else {
        return;
    };
    let ids = relation.ids(join, out.id).into_iter();
    out.values
        .extend(ids.map(|(field, id)| (field, Indexed::Keyword(id))));
    let field = join.field.to_owned();
    out.values.push((field, Indexed::Keyword(relation.name)));
}

/// Adds what `field` indexes of `value`, which is no array, and the multi-fields of `text`.
fn scalar(field: &FieldType, path: &str, value: &Value, out: &mut Found<'_>) {
    if let Some(counter) = out.mappings.counter(field, path) {
        let count = counter.count(value).and_then(Result::ok).map(Indexed::Long);
        out.values
            .extend(count.map(|count| (path.to_owned(), count)));
        sub_fields(field, path, value, out);
        return;
    }
    if let FieldType::Range(ends) = field {
        match ranges::read(ends, path, value, out.mappings.coerces(path)) {
            Ok(range) => out.values.push((path.to_owned(), Indexed::Range(range))),
            Err(unfit) if unfit.skips == Skips::Named => out.malformed.push(path.to_owned()),
            Err(_) => {}
        }
        sub_fields(field, path, value, out);
        return;
    }
    if out.reads == Reads::Index && out.mappings.constant(field, path).is_some() {
        // Every document has it already.
        return;
    }
    if matches!(field, FieldType::RankFeature) && out.reads == Reads::Index {
        feature(path, out.mappings.is_inverse(path), value, out);
        sub_fields(field, path, value, out);
        return;
    }
    if is_number(field) && !out.mappings.coerces(path) && uncoerced(field, value).is_some() {
        if !matches!(field, FieldType::ScaledFloat(_)) {
            out.malformed.push(path.to_owned());
        }
        return;
    }
    if is_number(field) && value == "" {
        out.null(field, path);
        return;
    }
    match coerce(field, value) {
        Some(indexed) => out.values.push((path.to_owned(), indexed)),
        None if is_malformed(field, value) => out.malformed.push(path.to_owned()),
        None => {}
    }
    sub_fields(field, path, value, out);
}

/// Adds what the index keeps of the number `value` at `path`; [`crate::document`] refuses one that it cannot keep.
fn feature(path: &str, is_inverse: bool, value: &Value, out: &mut Found<'_>) {
    let kept =
        features::read(value).and_then(|number| features::kept(number, is_inverse, path, path));
    let kept = kept.ok().filter(|_| !value.is_null());
    out.values
        .extend(kept.map(|kept| (path.to_owned(), Indexed::Long(kept))));
}

/// Calls `read` with `value`, or with every item of it when it is a list: a multi-field gets one item at a time.
fn each(value: &Value, read: &mut dyn FnMut(&Value)) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| each(item, read)),
        _ => read(value),
    }
}

/// Adds what the multi-fields of `field` index of `value`.
fn sub_fields(field: &FieldType, path: &str, value: &Value, out: &mut Found<'_>) {
    for (name, sub) in field.fields() {
        values(sub, &format!("{path}.{name}"), value, out);
    }
}

/// Adds the points of a `geo_point` or an `xy_point` field's `value` to `out`; `false` when one is no point, which takes away those before it.
pub(super) fn read_points(field: &FieldType, value: &Value, out: &mut Vec<Indexed>) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) if !is_coordinates(field, value) => {
            let mut are_points = true;
            for item in items {
                // One `null` among others is no point.
                if item.is_null() {
                    out.clear();
                    are_points = false;
                } else {
                    are_points &= read_points(field, item, out);
                }
            }
            are_points
        }
        // The altitude ends a point, and what follows it is none.
        Value::Array(items) if items.len() > 3 => {
            out.extend(coerce(field, &items[..3].into()));
            false
        }
        _ => {
            let point = coerce(field, value);
            if point.is_none() {
                out.clear();
            }
            let is_point = point.is_some();
            out.extend(point);
            is_point
        }
    }
}

/// Whether [`IGNORED`] names `field` for a `value` that does not fit it: OpenSearch leaves objects out without a word, and
/// what `keyword`, `text`, `boolean` and `scaled_float` fields skip, and numbers (not texts) out of `unsigned_long`'s range.
fn is_malformed(field: &FieldType, value: &Value) -> bool {
    match field {
        FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::Ip => !value.is_object(),
        FieldType::GeoShape(_) | FieldType::XyShape(_) => true,
        FieldType::ScaledFloat(_) => false,
        FieldType::UnsignedLong if value.is_number() => false,
        _ => is_number(field) && !value.is_object() && value != "",
    }
}
