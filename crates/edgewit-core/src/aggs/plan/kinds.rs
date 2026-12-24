//! Which field types an aggregation can use, and how it formats their numbers.

use crate::{
    aggs::{
        decimal::Decimal,
        request::{Agg, AggKind, Metric},
        values::Typed,
    },
    error::IndexError,
    mapping::DEFAULT_DATE_FORMAT,
};

/// The type `agg` reads the values of the field at `path`, mapped as a `kind`, as: `typed`, or what a `missing` value stands for on a field without a
/// mapping.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a type the aggregation cannot use.
pub fn check(agg: &Agg, path: &str, kind: &str, typed: Typed) -> Result<Typed, IndexError> {
    if kind == "knn_vector" {
        return Err(unsupported(agg, path, kind));
    }
    let given = match (&agg.kind, &typed) {
        (AggKind::Missing | AggKind::Metric(Metric::ValueCount), _) => return Ok(typed),
        (AggKind::GeoBounds { .. } | AggKind::GeoCentroid, Typed::GeoPoint | Typed::Unmapped) => {
            Typed::GeoPoint
        }
        (AggKind::WeightedAvg(_), Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape) => {
            return Err(not_a_number(path, kind));
        }
        (AggKind::Cardinality { .. } | AggKind::Terms { .. }, typing)
            if !matches!(typing, Typed::GeoPoint | Typed::Shape) =>
        {
            return Ok(typed);
        }
        (AggKind::GeoBounds { .. } | AggKind::GeoCentroid, _)
        | (_, Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape)
        | (AggKind::MedianAbsoluteDeviation { .. }, Typed::Bool | Typed::Date(_)) => {
            return Err(unsupported(agg, path, kind));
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

fn unsupported(agg: &Agg, path: &str, kind: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Field [{path}] of type [{kind}] is not supported for aggregation [{}]",
        agg.kind.name()
    ))
}

/// Refuses a `weighted_avg` whose weights, read as `typed` from the field at `path`, mapped as a `kind`, are not numbers.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_weight(typed: &Typed, path: &str, kind: &str) -> Result<(), IndexError> {
    match typed {
        Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape => {
            Err(not_a_number(path, kind))
        }
        _ => Ok(()),
    }
}

fn not_a_number(path: &str, kind: &str) -> IndexError {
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
    path: &str,
    kind: &str,
    typed: &Typed,
) -> Result<Option<Decimal>, IndexError> {
    let Some(format) = &agg.source.format else {
        return Ok(None);
    };
    match typed {
        Typed::Bool | Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape => {
            Err(IndexError::illegal_argument(format!(
                "Field [{path}] of type [{kind}] does not support custom formats"
            )))
        }
        Typed::Date(_) if !matches!(agg.kind, AggKind::WeightedAvg(_)) => Ok(None),
        _ if matches!(
            agg.kind,
            AggKind::DateHistogram { .. } | AggKind::Range { dates: Some(_), .. }
        ) =>
        {
            Ok(None)
        }
        // OpenSearch does not read the format of a field it has no mapping for.
        Typed::Unmapped => Ok(Decimal::parse(format).ok()),
        _ => Decimal::parse(format).map(Some),
    }
}
