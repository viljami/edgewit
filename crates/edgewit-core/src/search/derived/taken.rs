//! Derived fields as the source of the values of an aggregation.

use super::find;
use crate::{
    aggs::{
        request::{Agg, Source},
        value_type::ValueType,
    },
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings, derived::type_named},
};

/// The derived field that an aggregation reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub path: String,
    /// Its type, unless only the documents tell it.
    kind: Option<FieldType>,
}

/// Makes `source`, if the mappings have its field as a derived one, take the values of its script.
pub fn settle(source: &mut Source, mappings: &Mappings) {
    let Some(path) = &source.field else {
        return;
    };
    let Some((field, inner)) = find(mappings, path) else {
        return;
    };
    let kind = match inner {
        None => Some(&field.kind),
        Some(inner) => field.properties.as_ref().and_then(|all| all.get(inner)),
    };
    let kind = kind.and_then(|kind| type_named(kind).ok());
    source.value_type = Some(match kind {
        Some(FieldType::Long | FieldType::Double | FieldType::Float) => ValueType::Double,
        Some(FieldType::Boolean) => ValueType::Bool,
        Some(FieldType::Date(_)) => ValueType::Date,
        Some(FieldType::Ip) => ValueType::Ip,
        _ => ValueType::Text,
    });
    source.derived = Some(Taken {
        path: path.clone(),
        kind,
    });
    source.field = None;
    source.script = None;
}

/// Refuses `agg` if it cannot read the derived field `taken`.
///
/// # Errors
///
/// OpenSearch's, by the type of the field, and Edgewit's for one whose type only the documents tell.
pub fn check(agg: &Agg, taken: &Taken) -> Result<(), IndexError> {
    let path = &taken.path;
    let why = match (&taken.kind, agg.kind.name()) {
        (_, "significant_terms") => {
            format!(
                "SignificantText aggregation requires fields to be searchable, but [{path}] is not"
            )
        }
        // Its text has other rules.
        (_, "significant_text") => format!(
            "Field [{path}] has no analyzer, but SignificantText requires an analyzed field"
        ),
        (Some(FieldType::Text(_)), _) => return Err(fields::fielddata_disabled(path)),
        (Some(FieldType::GeoPoint), _) => {
            return Err(IndexError::of(
                ErrorKind::AggregationExecutionException,
                "value source of type [geopoint] is not supported by scripts",
            ));
        }
        (None, _) => format!(
            "an aggregation on [{path}] needs its type in Edgewit: name it in the [properties] of the derived field"
        ),
        _ => return Ok(()),
    };
    Err(IndexError::illegal_argument(why))
}
