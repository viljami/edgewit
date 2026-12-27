//! The fields that have a value for each document, to sort, aggregate and read by, and OpenSearch's errors for the
//! others.

use super::{RESERVED, SOURCE, VERSION, lookup, metadata};
use crate::{
    error::{ErrorKind, IndexError},
    mapping::{FieldType, Mappings, is_feature},
};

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

/// OpenSearch's error for a field of a type that has no per-document values.
#[must_use]
pub fn no_fielddata(path: &str, kind: &str) -> IndexError {
    let reason = format!("Fielddata is not supported on field [{path}] of type [{kind}]");
    IndexError::illegal_argument(reason)
}

/// OpenSearch's error for whoever asks for the values of an `hll` field.
#[must_use]
pub fn no_sketched_values() -> IndexError {
    IndexError::of(
        ErrorKind::UnsupportedOperationException,
        "HLL fields do not support getBytesValues",
    )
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
    if metadata(path).is_some() || [VERSION, SOURCE].contains(&path) {
        let name = path;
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
        Some(FieldType::Text(text)) if text.typed.is_some() => {
            Err(no_fielddata(path, text.type_name()))
        }
        Some(FieldType::Text(_)) => Err(fielddata_disabled(path)),
        Some(
            field @ (FieldType::Completion(_)
            | FieldType::Percolator
            | FieldType::XyPoint
            | FieldType::XyShape(_)),
        ) => Err(no_fielddata(path, field.name())),
        Some(field) if is_feature(field) => Err(IndexError::illegal_argument(format!(
            "[{}] fields do not support sorting, scripting or aggregating",
            field.name()
        ))),
        Some(_) if mappings.is_version(path) && !mappings.has_doc_values(path) => {
            Err(IndexError::illegal_argument(format!(
                "Field [{path}] does not have doc_values enabled"
            )))
        }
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
    if let Some(name) = RESERVED.into_iter().find(|name| *name == path) {
        return name;
    }
    let path = &*mappings.target(path);
    match lookup(mappings, path) {
        Some(FieldType::Text(text)) => text.type_name(),
        _ => mappings.type_name(path, field),
    }
}
