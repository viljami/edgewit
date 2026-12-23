//! The aggregations that sketch their values in a t-digest: `percentiles`, `percentile_ranks` and
//! `median_absolute_deviation`.
//! <https://docs.opensearch.org/3.10/aggregations/metric/percentile/>
//! <https://docs.opensearch.org/3.10/aggregations/metric/percentile-ranks/>
//! <https://docs.opensearch.org/3.10/aggregations/metric/median-absolute-deviation/>

use super::{
    body::{flag, invalid, invalid_in, number, unknown},
    request::AggKind,
    tdigest::{COMPRESSION, Digest, reduce},
    values::to_i64,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
};

/// OpenSearch's default percents.
const PERCENTS: [f64; 7] = [1.0, 5.0, 25.0, 50.0, 75.0, 95.0, 99.0];

/// OpenSearch's default `compression` for `median_absolute_deviation`.
const DEVIATION: f64 = 1000.0;

/// The aggregation of type `name`, `called` so in the request, with the parameters `fields` besides its field; `None` for another type.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or malformed parameter.
pub(super) fn parse(
    name: &str,
    called: &str,
    fields: &[&Field],
) -> Result<Option<AggKind>, IndexError> {
    Ok(Some(match name {
        "percentiles" => percentiles((name, called), "percents", fields)?,
        "percentile_ranks" => percentiles((name, called), "values", fields)?,
        "median_absolute_deviation" => {
            let mut compression = DEVIATION;
            for field in fields {
                if field.name != "compression" {
                    return Err(unknown(name, field));
                }
                compression = number(name, field)?;
                if compression <= 0.0 {
                    let cause = IndexError::illegal_argument(format!(
                        "[compression] must be greater than 0. Found [{compression:?}] in [{called}]"
                    ));
                    return Err(invalid(name, field).with_caused_by(cause));
                }
            }
            AggKind::MedianAbsoluteDeviation { compression }
        }
        _ => return Ok(None),
    }))
}

/// `percentiles`, whose `of` are percents, or `percentile_ranks`, whose `of` are values.
fn percentiles(
    (name, called): (&str, &str),
    key: &str,
    fields: &[&Field],
) -> Result<AggKind, IndexError> {
    let is_ranks = name == "percentile_ranks";
    let mut of = if is_ranks {
        Vec::new()
    } else {
        PERCENTS.to_vec()
    };
    let mut keyed = true;
    let mut compression = COMPRESSION;
    for field in fields {
        match field.name.as_str() {
            given if given == key => {
                let items = match &field.value.kind {
                    Kind::Array(items) => items.as_slice(),
                    _ => std::slice::from_ref(&field.value),
                };
                let numbers = items.iter().map(|item| match &item.kind {
                    Kind::Number(number) => number.as_f64(),
                    Kind::String(text) => text.trim().parse().ok(),
                    _ => None,
                });
                of = numbers
                    .collect::<Option<_>>()
                    .ok_or_else(|| invalid(name, field))?;
                if of.is_empty() {
                    let what = if is_ranks {
                        "must not be an empty array"
                    } else {
                        "must not be empty"
                    };
                    return Err(unbuilt(name, format!("[{key}] {what}: [{called}]")));
                }
            }
            "keyed" => keyed = flag(name, field)?,
            "tdigest" => compression = compressed(name, field)?,
            _ => return Err(unknown(name, field)),
        }
    }
    if of.is_empty() {
        return Err(unbuilt(
            name,
            format!("[{key}] must not be null: [{called}]"),
        ));
    }
    if let Some(of) = of
        .iter()
        .find(|of| !is_ranks && !(0.0..=100.0).contains(*of))
    {
        return Err(unbuilt(
            name,
            format!("percent must be in [0,100], got [{of:?}]: [{called}]"),
        ));
    }
    of.sort_by(f64::total_cmp);
    Ok(AggKind::Percentiles {
        of,
        is_ranks,
        keyed,
        compression,
    })
}

fn unbuilt(name: &str, why: String) -> IndexError {
    let what = format!("Failed to build [{name}] after last required field arrived");
    IndexError::of(ErrorKind::XContentParseException, what)
        .with_caused_by(IndexError::illegal_argument(why))
}

/// The `compression` of a `tdigest` object.
fn compressed(agg: &str, field: &Field) -> Result<f64, IndexError> {
    let mut compression = COMPRESSION;
    for option in field.value.fields().ok_or_else(|| invalid(agg, field))? {
        if option.name != "compression" {
            let cause = unknown("tdigest", option);
            return Err(invalid_in(agg, field, option, cause));
        }
        compression = number("tdigest", option)?;
        if compression < 0.0 {
            let cause = IndexError::illegal_argument(format!(
                "[compression] must be greater than or equal to 0. Found [{compression:?}]"
            ));
            let cause = invalid("tdigest", option).with_caused_by(cause);
            return Err(invalid_in(agg, field, option, cause));
        }
    }
    Ok(compression)
}

/// The percent of the values in `digest` below `value`, a half of those at it included.
pub(super) fn rank(digest: &mut Digest, value: f64) -> f64 {
    digest.cdf(value).clamp(0.0, 1.0) * 100.0
}

/// What `percentiles` shows for the percent `of`, or `percentile_ranks` for the value; `NaN` without values.
pub(super) fn shown(digest: &mut Digest, is_ranks: bool, of: f64) -> f64 {
    if digest.size() == 0.0 {
        f64::NAN
    } else if is_ranks {
        rank(digest, of)
    } else {
        digest.quantile(of / 100.0)
    }
}

/// The median distance of the values in `shards` from their median; `NaN` without values.
pub(super) fn deviation(shards: &mut [Digest], compression: f64) -> f64 {
    let mut values = if let [only] = shards {
        // OpenSearch shows the deviation that the only shard computed.
        only.clone()
    } else {
        // Each shard computes its own deviation before it sends its digest, which compresses it once more.
        for shard in shards.iter_mut() {
            shard.settle();
            shard.centroids();
        }
        reduce(shards, compression)
    };
    if values.size() == 0.0 {
        return f64::NAN;
    }
    let median = values.quantile(0.5);
    let mut distances = Digest::new(compression);
    for (mean, weight) in values.centroids() {
        // One by one, as OpenSearch adds them: a centroid added whole gives another digest.
        for _ in 0..to_i64(weight) {
            distances.add((median - mean).abs(), 1.0);
        }
    }
    distances.quantile(0.5)
}

#[cfg(test)]
mod tests;
