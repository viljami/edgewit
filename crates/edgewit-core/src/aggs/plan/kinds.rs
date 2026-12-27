//! Which field types an aggregation can use, and how it formats their numbers.

use crate::{
    aggs::{
        decimal::Decimal,
        request::{Agg, AggKind, Metric},
        values::Typed,
    },
    date_format::check_given,
    error::{ErrorKind, IndexError},
    fields::no_sketched_values,
    mapping::{DEFAULT_DATE_FORMAT, FieldType},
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
    if typed == Typed::Range {
        return check_ranges(agg, path, kind).map(|()| typed);
    }
    if typed == Typed::Sketch {
        return check_sketch(agg, path, kind).map(|()| typed);
    }
    let given = match (&agg.kind, &typed) {
        (AggKind::Missing | AggKind::Metric(Metric::ValueCount), _) => return Ok(typed),
        (
            AggKind::GeoBounds { .. }
            | AggKind::GeoCentroid
            | AggKind::GeoDistance(_)
            | AggKind::Grid(_),
            Typed::GeoPoint | Typed::Unmapped,
        ) => Typed::GeoPoint,
        (AggKind::GeoBounds { .. }, Typed::Shape) => return Ok(Typed::Pieces),
        (AggKind::Grid(cells), Typed::Shape) if cells.takes_shapes() => return Ok(Typed::Pieces),
        (AggKind::Sampler(_), typed)
            if !matches!(typed, Typed::Ip | Typed::GeoPoint | Typed::Shape) =>
        {
            return Ok(typed.clone());
        }
        (AggKind::IpRange(_), Typed::Ip | Typed::Unmapped) => Typed::Ip,
        (AggKind::WeightedAvg(_), Typed::Keyword | Typed::Ip | Typed::GeoPoint | Typed::Shape) => {
            return Err(not_a_number(path, kind));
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
            return Err(unsupported(agg, path, kind));
        }
        (AggKind::DateHistogram { .. } | AggKind::Range { dates: Some(_), .. }, _) => {
            let format = agg.source.format.as_deref();
            Typed::Date(format.unwrap_or(DEFAULT_DATE_FORMAT).to_owned())
        }
        _ => Typed::Double,
    };
    let is_given = agg.source.missing.is_some()
        || matches!(
            agg.kind,
            AggKind::DateHistogram { .. } | AggKind::Range { dates: Some(_), .. }
        );
    let is_given = is_given && typed == Typed::Unmapped;
    Ok(if is_given { given } else { typed })
}

/// Refuses an aggregation that neither counts the values of a field of ranges nor is a histogram of them.
fn check_ranges(agg: &Agg, path: &str, kind: &str) -> Result<(), IndexError> {
    match agg.kind {
        AggKind::Missing | AggKind::Metric(Metric::ValueCount) | AggKind::Cardinality { .. } => {}
        AggKind::Histogram { .. } | AggKind::DateHistogram { .. } if !agg.is_internal() => {}
        AggKind::WeightedAvg(_) => return Err(not_a_number(path, kind)),
        _ => return Err(unsupported(agg, path, kind)),
    }
    if agg.source.missing.is_some() {
        return Err(IndexError::illegal_argument(
            "Can't apply missing values on a class org.opensearch.search.aggregations.support.ValuesSource$Range",
        ));
    }
    Ok(())
}

/// Refuses an aggregation of sketches that is no `cardinality`.
fn check_sketch(agg: &Agg, path: &str, kind: &str) -> Result<(), IndexError> {
    match agg.kind {
        // The latter is refused as one that no query finds.
        AggKind::Cardinality { .. } | AggKind::Significant(_) => Ok(()),
        AggKind::WeightedAvg(_) => Err(not_a_number(path, kind)),
        AggKind::Missing
        | AggKind::Metric(Metric::ValueCount)
        | AggKind::Terms { .. }
        | AggKind::RareTerms(_)
        | AggKind::Sampler(_) => Err(no_sketched_values()),
        _ => Err(unsupported(agg, path, kind)),
    }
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
        Typed::Keyword
        | Typed::Ip
        | Typed::GeoPoint
        | Typed::Shape
        | Typed::Sketch
        | Typed::Range => Err(not_a_number(path, kind)),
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

/// Refuses a histogram of ranges whose `ends`, of a field mapped as a `kind`, it has no buckets for.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_ends(agg: &Agg, ends: &FieldType, kind: &str) -> Result<(), IndexError> {
    let why = match (&agg.kind, ends) {
        (AggKind::Histogram { .. }, FieldType::Ip) => {
            format!("Expected numeric range type but found non-numeric range [{kind}]")
        }
        (AggKind::DateHistogram { .. }, ends) if !matches!(ends, FieldType::Date(_)) => {
            format!("Expected date range type but found range type [{kind}]")
        }
        _ => return Ok(()),
    };
    Err(IndexError::illegal_argument(why))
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
/// OpenSearch's `illegal_argument_exception` for a type without formats and for a malformed pattern, of numbers or dates.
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
        Typed::Bool
        | Typed::Keyword
        | Typed::Ip
        | Typed::GeoPoint
        | Typed::Shape
        | Typed::Sketch
        | Typed::Range => Err(IndexError::illegal_argument(format!(
            "Field [{path}] of type [{kind}] does not support custom formats"
        ))),
        Typed::Date(_) if !matches!(agg.kind, AggKind::WeightedAvg(_)) => {
            check_given(format).map(|()| None)
        }
        _ if matches!(
            agg.kind,
            AggKind::DateHistogram { .. }
                | AggKind::AutoDates(_)
                | AggKind::Range { dates: Some(_), .. }
        ) =>
        {
            check_given(format).map(|()| None)
        }
        // OpenSearch does not read the format of a field it has no mapping for.
        Typed::Unmapped => Ok(Decimal::parse(format).ok()),
        _ => Decimal::parse(format).map(Some),
    }
}
