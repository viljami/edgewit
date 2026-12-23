//! The values of a document's mapped fields as tantivy indexes them (ADR 0008): keywords as text, integer types as
//! `i64`, `double` and `float` as `f64` (a `float` at `f32` precision, as OpenSearch stores it), booleans, and dates
//! as epoch milliseconds in an `i64`. Search reads query values through the same coercions.

use serde_json::{Map, Value};

use self::completions::completes;
use crate::{
    analysis::Analyzer,
    completion::contexts::Contexts,
    error::IndexError,
    geo::shape::pieces::Indexable,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings, Properties, flat},
};

/// One indexed value.
#[derive(Debug, Clone, PartialEq)]
pub enum Indexed {
    Keyword(String),
    Long(i64),
    /// An `unsigned_long`.
    Unsigned(u64),
    Double(f64),
    /// A `half_float` as it was given; the index has [`crate::decimal::half`] of it.
    Half(f32),
    Bool(bool),
    Date(i64),
    /// A `date_nanos`, in nanoseconds.
    Nanos(i64),
    /// A `text` value and the analyzer that indexes it.
    Text(String, Analyzer),
    /// A shape, cut into the pieces that a query looks at.
    Shape(Box<Indexable>),
}

/// The metadata field that holds a document's custom routing (ADR 0097), in every index: a keyword without doc values.
pub const ROUTING: &str = "_routing";

/// The metadata field that names the fields with values that did not fit them, in every index (ADR 0162): as [`ROUTING`].
pub const IGNORED: &str = "_ignored";

/// The metadata fields that queries look up as keywords.
pub const METADATA: [&str; 2] = [IGNORED, ROUTING];

/// OpenSearch's metadata fields that neither a document nor a mapping may give a value or a type. `_doc_count`, which a
/// document may give, is a field like any other here.
const RESERVED: [&str; 10] = [
    "_data_stream_timestamp",
    "_field_names",
    "_id",
    IGNORED,
    "_index",
    "_nested_path",
    ROUTING,
    "_seq_no",
    "_source",
    "_version",
];

/// Whether the field at `path` is one that OpenSearch keeps to itself: `_id` is, `user._id` is not.
#[must_use]
pub fn is_reserved(path: &str) -> bool {
    RESERVED.contains(&path)
}

/// The metadata field at `path`.
#[must_use]
pub fn metadata(path: &str) -> Option<&'static str> {
    METADATA.into_iter().find(|name| *name == path)
}

/// The mapped field at a dotted `path`, objects and multi-fields (`title.raw`) included, or one of [`METADATA`] that
/// the user may read. An alias is the field it stands for, and a `flat_object`, or any path inside one, a `keyword`.
#[must_use]
pub fn lookup<'a>(mappings: &'a Mappings, path: &str) -> Option<&'a FieldType> {
    if let Some(name) = metadata(path) {
        // It names fields, also those that the user may not see.
        let hidden = name == IGNORED && mappings.hides_fields();
        return (!hidden).then_some(&FieldType::Keyword);
    }
    let field = match lookup_in(&mappings.properties, path) {
        Some(FieldType::Alias(_)) | None => {
            lookup_in(&mappings.properties, &mappings.target(path))?
        }
        Some(field) => field,
    };
    Some(match field {
        FieldType::FlatObject => &FieldType::Keyword,
        field => field,
    })
}

/// The field at a dotted `path` under `properties`; the `flat_object` for a path inside one.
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
            FieldType::FlatObject => return Some(field),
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

/// Whether the field at `path` is a `match_only_text`.
#[must_use]
pub fn is_match_only(mappings: &Mappings, path: &str) -> bool {
    matches!(lookup(mappings, path), Some(FieldType::Text(text)) if text.match_only)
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

fn no_fielddata(path: &str, kind: &str) -> IndexError {
    let reason = format!("Fielddata is not supported on field [{path}] of type [{kind}]");
    IndexError::illegal_argument(reason)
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
    if let Some(name) = metadata(path) {
        return Err(no_fielddata(name, name));
    }
    let path = &*mappings.target(path);
    if mappings.flat(path) == Some(path) {
        return Err(IndexError::illegal_argument(format!(
            "Field [{path}] of type [flat_object] does not support doc_value in root field"
        )));
    }
    match lookup(mappings, path) {
        Some(FieldType::Text(_)) => Err(fielddata_disabled(path)),
        Some(field @ FieldType::Completion(_)) => Err(no_fielddata(path, field.name())),
        Some(field) if !mappings.has_doc_values(path) => {
            Err(IndexError::illegal_argument(format!(
                "Can't load fielddata on [{path}] because fielddata is unsupported on fields of type [{}]. Use doc \
                 values instead.",
                mappings.type_name(path, field)
            )))
        }
        field => Ok(field),
    }
}

/// The date format of a date field: its own, or OpenSearch's default.
#[must_use]
pub fn date_format(field: &FieldType) -> &str {
    match field {
        FieldType::Date(Some(format)) | FieldType::DateNanos(Some(format)) => format,
        _ => DEFAULT_DATE_FORMAT,
    }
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

/// Whether `field` is of one of the number types.
#[must_use]
pub fn is_number(field: &FieldType) -> bool {
    matches!(
        field,
        FieldType::Long
            | FieldType::Integer
            | FieldType::Short
            | FieldType::Byte
            | FieldType::Double
            | FieldType::Float
            | FieldType::UnsignedLong
            | FieldType::HalfFloat
            | FieldType::ScaledFloat(_)
    )
}

/// What a walk over a document finds.
#[derive(Default)]
struct Found {
    /// The values, each with its field's dotted path.
    values: Vec<(String, Indexed)>,
    /// The paths of the fields with a value that does not fit, once for each such value.
    malformed: Vec<String>,
    /// The paths of the `completion` fields with a blank text.
    blank: Vec<String>,
    /// The values of `completion` fields with contexts, which may be those of other fields.
    waiting: Vec<(String, Value)>,
    /// The fields that conflict with the mapping.
    conflicts: Conflicts,
}

impl Found {
    fn read(mappings: &Mappings, source: &str) -> Self {
        let mut found = Self::default();
        if let Ok(Value::Object(document)) = serde_json::from_str::<Value>(source) {
            found = Self::of(mappings, &document);
            found.complete(mappings);
        }
        found
    }

    /// What `document` has, but for the texts to complete in a context.
    fn of(mappings: &Mappings, document: &Map<String, Value>) -> Self {
        let mut found = Self::default();
        object(&mappings.properties, "", document, &mut found);
        found.conflicts = Conflicts::of(mappings, document);
        found.leave_out_conflicts();
        found
    }

    fn leave_out_conflicts(&mut self) {
        let conflicts = &self.conflicts;
        self.values.retain(|(path, _)| !conflicts.cover(path));
        self.malformed.retain(|path| !conflicts.cover(path));
        self.blank.retain(|path| !conflicts.cover(path));
        self.waiting.retain(|(path, _)| !conflicts.cover(path));
    }

    /// The values that `mappings` keep, as they are indexed.
    fn kept(mut self, mappings: &Mappings) -> Vec<(String, Indexed)> {
        self.values
            .retain(|(path, value)| !is_ignored(mappings, path, value));
        normalize(mappings, &mut self.values);
        self.values
    }

    /// The fields whose values were skipped, each once.
    fn skipped(&mut self, mappings: &Mappings) -> Vec<String> {
        let mut names = std::mem::take(&mut self.malformed);
        names.retain(|path| mappings.skips_malformed(path));
        names.append(&mut self.blank);
        names.extend(std::mem::take(&mut self.conflicts).into_paths());
        names.sort_unstable();
        names.dedup();
        names
    }
}

/// The fields of the document `source` that `_ignored` names: those with a value that did not fit.
#[must_use]
pub fn ignored(mappings: &Mappings, source: &str) -> Vec<String> {
    if mappings.may_skip_malformed() || completes(&mappings.properties) {
        Found::read(mappings, source).skipped(mappings)
    } else {
        Vec::new()
    }
}

/// Every mapped value of a document `source` that passed [`crate::document::check`], with its dotted path.
/// Unmapped fields (`dynamic: false`) are left out, as OpenSearch does not index them, and so are `keyword` values
/// longer than `ignore_above`.
#[must_use]
pub fn extract(mappings: &Mappings, source: &str) -> Vec<(String, Indexed)> {
    Found::read(mappings, source).kept(mappings)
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
/// longest to write. [`IGNORED`] comes last.
#[must_use]
pub fn indexed(mappings: &Mappings, source: &str) -> Vec<(String, Indexed)> {
    let mut found = Found::read(mappings, source);
    let skipped = found.skipped(mappings);
    let mut out = found.kept(mappings);
    out.retain(|(path, value)| is_indexed(mappings, path, value));
    let names = skipped.into_iter().map(Indexed::Keyword);
    out.extend(names.map(|name| (IGNORED.to_owned(), name)));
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
    let mut found = Found::default();
    if let Some(FieldType::Object(properties)) = lookup(mappings, path) {
        objects(properties, path, value, &mut found);
    }
    found.complete(mappings);
    let is_left_out = |path: &str| {
        without.iter().any(|field| {
            path.strip_prefix(field.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        })
    };
    let mut out = found.kept(mappings);
    out.retain(|(path, value)| is_indexed(mappings, path, value) && !is_left_out(path));
    out
}

fn object(properties: &Properties, path: &str, object: &Map<String, Value>, out: &mut Found) {
    for (key, value) in object {
        field(properties, path, key, value, out);
    }
}

fn field(properties: &Properties, path: &str, key: &str, value: &Value, out: &mut Found) {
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

fn objects(properties: &Properties, path: &str, value: &Value, out: &mut Found) {
    match value {
        Value::Object(inner) => object(properties, path, inner, out),
        Value::Array(items) => items
            .iter()
            .for_each(|item| objects(properties, path, item, out)),
        _ => {}
    }
}

fn values(field: &FieldType, path: &str, value: &Value, out: &mut Found) {
    match value {
        Value::Null => {}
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
        // One bad point leaves out all of the field's points, as in OpenSearch.
        _ if matches!(field, FieldType::GeoPoint) => {
            let mut points = Vec::new();
            if read_points(field, value, &mut points) {
                let points = points.into_iter().map(|point| (path.to_owned(), point));
                out.values.extend(points);
            } else {
                out.malformed.push(path.to_owned());
            }
        }
        Value::Array(items) => {
            for item in items {
                values(field, path, item, out);
            }
        }
        _ => scalar(field, path, value, out),
    }
}

/// Adds what `field` indexes of `value`, which is no array, and the multi-fields of `text`.
fn scalar(field: &FieldType, path: &str, value: &Value, out: &mut Found) {
    match coerce(field, value) {
        Some(indexed) => out.values.push((path.to_owned(), indexed)),
        None if is_malformed(field, value) => out.malformed.push(path.to_owned()),
        None => {}
    }
    if let FieldType::Text(text) = field {
        for (name, sub) in &text.fields {
            values(sub, &format!("{path}.{name}"), value, out);
        }
    }
}

/// Adds the points of a `geo_point` field's `value` to `out`; `false` when one is no point.
fn read_points(field: &FieldType, value: &Value, out: &mut Vec<Indexed>) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) if !is_coordinates(field, value) => {
            items.iter().all(|item| read_points(field, item, out))
        }
        _ => coerce(field, value).map(|point| out.push(point)).is_some(),
    }
}

/// Whether [`IGNORED`] names `field` for a `value` that does not fit it: OpenSearch leaves objects out without a word, and
/// what `keyword`, `text`, `boolean` and `scaled_float` fields skip, and numbers (not texts) out of `unsigned_long`'s range.
fn is_malformed(field: &FieldType, value: &Value) -> bool {
    match field {
        FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::Ip => !value.is_object(),
        FieldType::GeoShape(_) => true,
        FieldType::ScaledFloat(_) => false,
        FieldType::UnsignedLong if value.is_number() => false,
        _ => is_number(field) && !value.is_object() && value != "",
    }
}

mod coerce;
mod completions;
mod conflicts;

pub use coerce::coerce;
pub use completions::{check_contexts, completions};
pub use conflicts::Conflicts;

#[cfg(test)]
mod tests;
