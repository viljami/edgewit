//! The fields that `fields` and `docvalue_fields` name, and which of them take a `format`.

use super::FieldSpec;
use crate::{
    aggs::decimal::Decimal,
    catalog::glob_matches,
    date_format::check_given,
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
    moment::Unit,
};

/// The number of documents that a document stands for: OpenSearch has the field in every index, without fielddata.
const DOC_COUNT: &str = "_doc_count";

/// Whether `docvalue_fields` takes a pattern for the numbers of `field`.
pub(super) fn is_number(field: &FieldType) -> bool {
    use FieldType::{
        Byte, Double, Float, HalfFloat, Integer, Long, ScaledFloat, Short, UnsignedLong,
    };
    matches!(
        field,
        Byte | Short | Integer | Long | HalfFloat | Float | Double | ScaledFloat(_) | UnsignedLong
    )
}

/// A mapped leaf that is shown.
pub(super) struct Chosen<'a> {
    pub path: String,
    pub field: &'a FieldType,
    pub format: Option<String>,
}

/// The mapped leaves that `specs` name, with their types and formats: for `fields` each once, as the last one names it.
///
/// # Errors
///
/// OpenSearch's for a field without doc values, and for a `format` on one that has none.
pub(super) fn resolve<'a>(
    mappings: &'a Mappings,
    specs: &[FieldSpec],
    docvalues: bool,
) -> Result<Vec<Chosen<'a>>, IndexError> {
    let mut out = Vec::new();
    if specs.is_empty() {
        return Ok(out);
    }
    if docvalues {
        let is_named = |name| {
            specs
                .iter()
                .any(|spec| spec.field.starts_with('_') && glob_matches(&spec.field, name))
        };
        for name in fields::METADATA {
            if is_named(name) {
                fields::with_doc_values(mappings, name)?;
            }
        }
        if is_named(DOC_COUNT) {
            let formatted = specs
                .iter()
                .any(|spec| glob_matches(&spec.field, DOC_COUNT) && spec.format.is_some());
            return Err(IndexError::illegal_argument(if formatted {
                format!("Field [{DOC_COUNT}] of type [{DOC_COUNT}] does not support custom formats")
            } else {
                format!("Fielddata is not supported on field [{DOC_COUNT}] of type [{DOC_COUNT}]")
            }));
        }
    }
    // A path inside a `flat_object` is in no mapping: only its name asks for it.
    let inside = specs
        .iter()
        .map(|spec| spec.field.clone())
        .filter(|path| mappings.flat(&mappings.target(path)).is_some());
    let mut leaves: Vec<String> = fields::leaves(mappings).into_iter().chain(inside).collect();
    leaves.sort_unstable();
    leaves.dedup();
    let named = leaves.iter().flat_map(|leaf| {
        let naming = specs.iter().filter(|spec| glob_matches(&spec.field, leaf));
        naming.map(move |spec| (leaf, spec))
    });
    for (leaf, spec) in named {
        if !docvalues && mappings.is_join_parent(leaf) {
            if spec.field.contains('*') {
                continue;
            }
            return Err(IndexError::of(
                ErrorKind::UnsupportedOperationException,
                "Cannot fetch values for internal field [parent].",
            ));
        }
        let found = if docvalues {
            fields::with_doc_values(mappings, leaf)?
        } else {
            fields::lookup(mappings, leaf)
        };
        let Some(field) = found else {
            continue;
        };
        if spec.format.is_some() && mappings.flat(&mappings.target(leaf)).is_some() {
            return Err(IndexError::illegal_argument(format!(
                "Field [{leaf}] of type [flat_object] doesn't support formats."
            )));
        }
        if docvalues && matches!(field, FieldType::Hll(_)) {
            return Err(fields::no_sketched_values());
        }
        if docvalues && matches!(field, FieldType::GeoShape(_) | FieldType::Range(_)) {
            return Err(IndexError::illegal_argument(format!(
                "Field [{leaf}] of type [{}] is not supported in [docvalue_fields] by Edgewit",
                field.name()
            )));
        }
        if let Some(format) = &spec.format {
            check_format(mappings, (leaf, field), format, docvalues)?;
        }
        if !docvalues && out.last().is_some_and(|last| last.path == *leaf) {
            out.pop();
        }
        out.push(Chosen {
            path: leaf.clone(),
            field,
            format: spec.format.clone(),
        });
    }
    Ok(out)
}

/// Refuses a `format` that the `field`, found at `leaf`, does not take.
fn check_format(
    mappings: &Mappings,
    (leaf, field): (&str, &FieldType),
    format: &str,
    docvalues: bool,
) -> Result<(), IndexError> {
    let target = mappings.target(leaf);
    let kind = fields::mapped_name(mappings, &target, field);
    let why = match field {
        FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator
            if !docvalues =>
        {
            " doesn't support formats.".to_owned()
        }
        FieldType::GeoShape(_) | FieldType::XyShape(_) | FieldType::Binary(_) => return Ok(()),
        FieldType::Range(ends) if Unit::of(ends).is_some() => return check_given(format),
        field if Unit::of(field).is_some() => return check_given(format),
        field if docvalues && is_number(field) || is_count(mappings, &target) => {
            return Decimal::parse(format).map(|_| ());
        }
        FieldType::GeoPoint | FieldType::XyPoint
            if !docvalues && matches!(format, "geojson" | "wkt") =>
        {
            return Ok(());
        }
        FieldType::GeoPoint | FieldType::XyPoint if !docvalues => {
            return Err(IndexError::illegal_argument(format!(
                "Unrecognized geometry format [{format}]."
            )));
        }
        FieldType::RankFeature => format!(" of type [{kind}] doesn't support formats."),
        _ if docvalues => format!(" of type [{kind}] does not support custom formats"),
        _ => format!(" of type [{kind}] doesn't support formats."),
    };
    Err(IndexError::illegal_argument(format!(
        "Field [{target}]{why}"
    )))
}

/// Whether the field at `target` is a `token_count`, which `fields` shows in a pattern too.
pub(super) fn is_count(mappings: &Mappings, target: &str) -> bool {
    mappings.counts_words(target)
}
