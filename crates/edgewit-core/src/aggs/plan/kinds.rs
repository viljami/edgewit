//! Which field types an aggregation can use, and how it formats their numbers.

use crate::{
    aggs::{
        decimal::Decimal,
        request::{Agg, AggKind, Metric},
        values::Typed,
    },
    error::{ErrorKind, IndexError},
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings},
};

/// The type `agg` reads the values of `field` as: `typed`, or what a `missing` value stands for on a field without a
/// mapping.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a type the aggregation cannot use.
pub fn check(
    agg: &Agg,
    (path, mappings): (&str, &Mappings),
    field: Option<&FieldType>,
    typed: Typed,
) -> Result<Typed, IndexError> {
    let given = match (&agg.kind, &typed) {
        (AggKind::Missing | AggKind::Metric(Metric::ValueCount), _) => return Ok(typed),
        (
            AggKind::GeoBounds { .. }
            | AggKind::GeoCentroid
            | AggKind::GeoDistance(_)
            | AggKind::Grid(_),
            Typed::GeoPoint | Typed::Unmapped,
        ) => Typed::GeoPoint,
        (AggKind::Sampler(_), typed)
            if !matches!(typed, Typed::Ip | Typed::GeoPoint | Typed::Shape) =>
        {
            return Ok(typed.clone());
        }
        (AggKind::IpRange(_), Typed::Ip | Typed::Unmapped) => Typed::Ip,
        (AggKind::WeightedAvg(_), Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape) => {
            return Err(not_a_number((path, mappings), field));
        }
        (
            AggKind::Cardinality { .. }
            | AggKind::Terms { .. }
            | AggKind::RareTerms(_)
            | AggKind::Significant(_),
            typing,
        ) if !matches!(typing, Typed::GeoPoint | Typed::Shape) => {
            return Ok(typed);
        }
        (
            AggKind::GeoBounds { .. }
            | AggKind::GeoCentroid
            | AggKind::GeoDistance(_)
            | AggKind::Grid(_)
            | AggKind::IpRange(_)
            | AggKind::Varied(_)
            | AggKind::MedianAbsoluteDeviation { .. },
            Typed::Date(_) | Typed::Bool,
        )
        | (
            AggKind::GeoBounds { .. }
            | AggKind::GeoCentroid
            | AggKind::GeoDistance(_)
            | AggKind::Grid(_)
            | AggKind::IpRange(_),
            _,
        )
        | (_, Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape) => {
            let kind = type_name(mappings, path, field);
            return Err(IndexError::illegal_argument(format!(
                "Field [{path}] of type [{kind}] is not supported for aggregation [{}]",
                agg.kind.name()
            )));
        }
        (AggKind::DateHistogram { .. } | AggKind::Range { dates: Some(_), .. }, _) => {
            let format = agg.source.format.as_deref();
            Typed::Date(format.unwrap_or(DEFAULT_DATE_FORMAT).to_owned())
        }
        _ => Typed::Double,
    };
    let is_given = typed == Typed::Unmapped && agg.source.missing.is_some();
    Ok(if is_given { given } else { typed })
}

/// Refuses a `weighted_avg` whose weights, read from `field` at `path`, are not numbers.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_weight(
    (path, mappings): (&str, &Mappings),
    field: Option<&FieldType>,
) -> Result<(), IndexError> {
    match Typed::of(field, None) {
        Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape => {
            Err(not_a_number((path, mappings), field))
        }
        _ => Ok(()),
    }
}

/// Refuses a `rare_terms` or `significant_terms` whose values, read as `typed`, may be fractions.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` and `unsupported_operation_exception`.
pub fn check_whole(agg: &Agg, typed: &Typed) -> Result<(), IndexError> {
    match agg.kind {
        _ if !matches!(typed, Typed::Double | Typed::Float) => Ok(()),
        AggKind::RareTerms(_) => Err(IndexError::illegal_argument(
            "RareTerms aggregation does not support floating point fields.",
        )),
        AggKind::Significant(_) => Err(IndexError::of(
            ErrorKind::UnsupportedOperationException,
            "No support for examining floating point numerics",
        )),
        _ => Ok(()),
    }
}

/// The type of the field at `path`, as OpenSearch names it.
fn type_name(mappings: &Mappings, path: &str, field: Option<&FieldType>) -> &'static str {
    field.map_or("keyword", |field| mappings.type_name(path, field))
}

fn not_a_number((path, mappings): (&str, &Mappings), field: Option<&FieldType>) -> IndexError {
    let kind = type_name(mappings, path, field);
    IndexError::illegal_argument(format!(
        "Expected numeric type on field [{path}], but got [{kind}]"
    ))
}

/// The aggregation's `format` as a pattern for numbers; `None` without one, and for dates, whose format it is.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a type without formats and for a malformed pattern.
pub fn decimal(
    agg: &Agg,
    (path, mappings): (&str, &Mappings),
    field: Option<&FieldType>,
    typed: &Typed,
) -> Result<Option<Decimal>, IndexError> {
    let Some(format) = &agg.source.format else {
        return Ok(None);
    };
    match (typed, field) {
        (Typed::Bool | Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape, Some(_)) => {
            Err(IndexError::illegal_argument(format!(
                "Field [{path}] of type [{}] does not support custom formats",
                type_name(mappings, path, field)
            )))
        }
        (Typed::Date(_), _) if !matches!(agg.kind, AggKind::WeightedAvg(_)) => Ok(None),
        _ if matches!(
            agg.kind,
            AggKind::DateHistogram { .. } | AggKind::Range { dates: Some(_), .. }
        ) =>
        {
            Ok(None)
        }
        // OpenSearch does not read the format of a field it has no mapping for.
        (Typed::Unmapped, _) => Ok(Decimal::parse(format).ok()),
        _ => Decimal::parse(format).map(Some),
    }
}
