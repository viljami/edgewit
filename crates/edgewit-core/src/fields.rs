//! The values of a document's mapped fields as tantivy indexes them (ADR 0008): keywords as text, integer types as
//! `i64`, `double` and `float` as `f64` (a `float` at `f32` precision, as OpenSearch stores it), booleans, and dates
//! as epoch milliseconds in an `i64`. Search reads query values through the same coercions.

use serde_json::Value;

use self::{
    completions::completes,
    walk::{Found, Reads, objects},
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    geo::shape::pieces::Indexable,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings, Properties},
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

/// The metadata fields that every document has.
pub const IN_EVERY_DOCUMENT: [&str; 4] = ["_id", "_index", "_seq_no", "_version"];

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
pub fn lookup_in<'a>(properties: &'a Properties, path: &str) -> Option<&'a FieldType> {
    whole(properties, path).map(FieldType::main)
}

/// The multi-fields of the field at a dotted `path`.
pub(crate) fn multi_fields<'a>(mappings: &'a Mappings, path: &str) -> Option<&'a Properties> {
    whole(&mappings.properties, path).map(FieldType::fields)
}

/// As [`lookup_in`], with the field's multi-fields.
pub(crate) fn whole<'a>(mut properties: &'a Properties, path: &str) -> Option<&'a FieldType> {
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        let field = properties.get(part)?;
        if parts.peek().is_none() {
            return Some(field);
        }
        properties = match field {
            FieldType::Object(inner) => inner,
            FieldType::FlatObject => return Some(field),
            field => field.fields(),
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
                field if field.fields().is_empty() => out.push(path),
                field => {
                    out.push(path.clone());
                    walk(field.fields(), &path, out);
                }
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
/// OpenSearch's `illegal_argument_exception` for a `text` field without `fielddata`, and for one with `doc_values: false`.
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
        // Its words are read as the values of a `keyword` field are.
        Some(FieldType::Text(_)) if mappings.has_fielddata(path) => Ok(Some(&FieldType::Keyword)),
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

/// The type that the field at `path`, read as `field`, is mapped as.
#[must_use]
pub fn mapped_name(mappings: &Mappings, path: &str, field: &FieldType) -> &'static str {
    let path = &*mappings.target(path);
    match lookup(mappings, path) {
        Some(FieldType::Text(text)) => text.type_name(),
        _ => mappings.type_name(path, field),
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

/// The fields of the document `source` that `_ignored` names: those with a value that did not fit.
#[must_use]
pub fn ignored(mappings: &Mappings, source: &str) -> Vec<String> {
    if mappings.may_skip_malformed() || completes(&mappings.properties) {
        Found::read(mappings, source, Reads::Index).skipped(mappings)
    } else {
        Vec::new()
    }
}

/// Every mapped value of a document `source` that passed [`crate::document::check`], with its dotted path.
/// Unmapped fields (`dynamic: false`) are left out, as OpenSearch does not index them, and so are `keyword` values
/// longer than `ignore_above`.
#[must_use]
pub fn extract(mappings: &Mappings, source: &str) -> Vec<(String, Indexed)> {
    Found::read(mappings, source, Reads::Index).kept(mappings)
}

/// The values of [`extract`] that `_source` has itself, for the `fields` of a search.
#[must_use]
pub fn of_source(mappings: &Mappings, source: &str) -> Vec<(String, Indexed)> {
    Found::read(mappings, source, Reads::Source).kept(mappings)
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
    let mut found = Found::read(mappings, source, Reads::Index);
    let skipped = found.skipped(mappings);
    let mut out = found.kept(mappings);
    out.retain(|(path, value)| is_indexed(mappings, path, value));
    kept::keep(mappings, &mut out);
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
    let mut found = Found::nothing(mappings, Reads::Index);
    if let Some(FieldType::Object(properties)) = lookup(mappings, path) {
        let value = mappings.with_copies_in(path, value);
        objects(properties, path, &value, &mut found);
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
    kept::keep(mappings, &mut out);
    out
}

mod coerce;
mod completions;
mod conflicts;
mod kept;
mod multi;
mod walk;

pub use coerce::coerce;
pub use completions::{check_contexts, completions};
pub use conflicts::Conflicts;
pub(crate) use multi::seen;

#[cfg(test)]
mod tests;
