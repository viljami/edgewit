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
    geo::shape::pieces::Indexable,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings, Properties},
    semver::Version,
    vector::DataType,
};

/// One indexed value.
#[derive(Debug, Clone, PartialEq)]
pub enum Indexed {
    Keyword(String),
    /// A `keyword` that has no term, only a column ([`Mappings::has_terms`]).
    Column(String),
    /// A `version`, whose term is not what its column has.
    Version(Box<Version>),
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
    /// The numbers of a `knn_vector`, of this type.
    Vector {
        data_type: DataType,
        vector: Vec<f32>,
        /// Whether a sketch of it is kept too.
        is_sketched: bool,
    },
    /// A `text` value and the analyzer that indexes it.
    Text(String, Analyzer),
    /// A range, as its field codes it ([`crate::ranges`]).
    Range(String),
    /// A shape, cut into the pieces that a query looks at.
    Shape(Box<Indexable>),
    /// Where an object of the `nested` field starts among the values, and where it ends.
    Object(Side),
}

/// An end of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    End,
    /// The field has no object at all.
    Neither,
}

/// The metadata field that holds a document's custom routing (ADR 0097), in every index: a keyword without doc values.
pub const ROUTING: &str = "_routing";

/// The metadata field with a document's id.
pub const ID: &str = "_id";
/// The metadata field with the name of a document's index.
pub const INDEX: &str = "_index";
/// The metadata field with the place of a document's last write among those of its shard.
pub const SEQ_NO: &str = "_seq_no";
/// The metadata field with how often a document was written.
pub const VERSION: &str = "_version";
/// The metadata field with a document as it was sent.
pub const SOURCE: &str = "_source";

/// The metadata field that names the fields with values that did not fit them, in every index (ADR 0162): as [`ROUTING`].
pub const IGNORED: &str = "_ignored";

/// The metadata fields that queries look up as keywords.
pub const METADATA: [&str; 2] = [IGNORED, ROUTING];

/// OpenSearch's metadata fields that neither a document nor a mapping may give a value or a type. `_doc_count`, which a
/// document may give, is a field like any other here.
const RESERVED: [&str; 10] = [
    "_data_stream_timestamp",
    "_field_names",
    ID,
    IGNORED,
    INDEX,
    "_nested_path",
    ROUTING,
    SEQ_NO,
    SOURCE,
    VERSION,
];

/// The metadata fields that every document has.
pub const IN_EVERY_DOCUMENT: [&str; 4] = [ID, INDEX, SEQ_NO, VERSION];

/// Whether the field at `path` is one that OpenSearch keeps to itself: `_id` is, `user._id` is not.
#[must_use]
pub fn is_reserved(path: &str) -> bool {
    RESERVED.contains(&path)
}

/// Whether queries find a metadata field at `path`.
#[must_use]
pub fn is_metadata(path: &str) -> bool {
    is_reserved(path) || metadata(path).is_some()
}

/// The metadata field at `path`.
#[must_use]
pub fn metadata(path: &str) -> Option<&'static str> {
    METADATA.into_iter().find(|name| *name == path)
}

/// The mapped field at a dotted `path`, objects and multi-fields (`title.raw`) included, or one of [`METADATA`] that
/// the user may read, `_id`, `_index` or `_seq_no`. An alias is the field it stands for, and a `flat_object`, or any path inside one, a `keyword`.
/// With [`Mappings::for_saved`], any other path is `text`.
#[must_use]
pub fn lookup<'a>(mappings: &'a Mappings, path: &str) -> Option<&'a FieldType> {
    mapped(mappings, path).or_else(|| mappings.unmapped_field())
}

/// As [`lookup`], for the fields that the index has.
#[must_use]
pub fn mapped<'a>(mappings: &'a Mappings, path: &str) -> Option<&'a FieldType> {
    if let Some(name) = metadata(path) {
        // It names fields, also those that the user may not see.
        let hidden = name == IGNORED && mappings.hides_fields();
        return (!hidden).then_some(&FieldType::Keyword);
    }
    match path {
        ID | INDEX => return Some(&FieldType::Keyword),
        SEQ_NO => return Some(&FieldType::Long),
        _ => {}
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

/// Where a document has the values of the field at `path`: at the field it is a multi-field of, if it is one.
#[must_use]
pub fn source_path<'a>(mappings: &Mappings, path: &'a str) -> &'a str {
    path.rsplit_once('.')
        .filter(|(outer, name)| {
            multi_fields(mappings, outer).is_some_and(|fields| fields.contains_key(*name))
        })
        .map_or(path, |(outer, _)| outer)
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

/// The date format of a date field: its own, or OpenSearch's default.
#[must_use]
pub fn date_format(field: &FieldType) -> &str {
    match field {
        FieldType::Date(Some(format)) | FieldType::DateNanos(Some(format)) => format,
        FieldType::Range(ends) => date_format(ends),
        _ => DEFAULT_DATE_FORMAT,
    }
}

/// Whether `value` is one `geo_point` or `xy_point` written as an array of numbers, not an array of points.
#[must_use]
pub fn is_coordinates(field: &FieldType, value: &Value) -> bool {
    matches!(field, FieldType::GeoPoint | FieldType::XyPoint)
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

/// Every mapped value of the document `id` with a `source` that passed [`crate::document::check`], with its dotted path.
/// Unmapped fields (`dynamic: false`) are left out, as OpenSearch does not index them, and so are `keyword` values
/// longer than `ignore_above`.
#[must_use]
pub fn extract(mappings: &Mappings, id: &str, source: &str) -> Vec<(String, Indexed)> {
    Found::indexed(mappings, id, source).kept(mappings)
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
pub fn indexed(mappings: &Mappings, id: &str, source: &str) -> Vec<(String, Indexed)> {
    let mut found = Found::with_objects(mappings, id, source);
    let skipped = found.skipped(mappings);
    let mut out = found.kept(mappings);
    out.retain(|(path, value)| is_indexed(mappings, path, value));
    kept::keep(mappings, &mut out);
    without_terms(mappings, &mut out);
    let names = skipped.into_iter().map(Indexed::Keyword);
    out.extend(names.map(|name| (IGNORED.to_owned(), name)));
    out
}

/// Reads the values of `version` fields.
fn versions(mappings: &Mappings, values: &mut [(String, Indexed)]) {
    for (path, value) in values {
        if let Indexed::Keyword(text) = value
            && mappings.is_version(path)
            && let Ok(version) = Version::parse(text)
        {
            *value = Indexed::Version(Box::new(version));
        }
    }
}

/// Leaves only the column of the `keyword` and `version` values whose field has no terms.
fn without_terms(mappings: &Mappings, values: &mut [(String, Indexed)]) {
    for (path, value) in values {
        if let Indexed::Keyword(text) = value
            && !mappings.has_terms(path)
            && matches!(lookup(mappings, path), Some(FieldType::Keyword))
        {
            *value = Indexed::Column(std::mem::take(text));
        }
        if let Indexed::Version(version) = value
            && !mappings.is_indexed(path)
        {
            *value = Indexed::Column(version.key());
        }
    }
}

fn is_indexed(mappings: &Mappings, path: &str, value: &Indexed) -> bool {
    match value {
        Indexed::Text(..) => mappings.is_indexed(path),
        Indexed::Keyword(_) | Indexed::Version(_) => {
            mappings.is_indexed(path) || mappings.has_doc_values(path)
        }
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
mod doc_values;
mod kept;
mod multi;
mod walk;

pub use coerce::coerce;
pub use completions::{check_contexts, completions};
pub use conflicts::Conflicts;
pub use doc_values::{
    fielddata_disabled, mapped_name, no_fielddata, no_sketched_values, with_doc_values,
};
pub(crate) use multi::seen;

#[cfg(test)]
mod tests;
