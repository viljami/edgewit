//! The body of one aggregation: its value source and its type's own parameters, with OpenSearch's
//! `x_content_parse_exception` for unknown or invalid ones.

use serde_json::Value;

use super::{
    histogram,
    request::{AggKind, Calendar, Metric, RangeSpec, Source},
    sample::DIVERSIFIED,
    significant::{self, text::NAME as TEXT},
    value_type::ValueType,
};
use crate::{
    error::IndexError,
    geo::cell::Grid,
    json_tree::{Field, Kind, Node, Pos},
    suggest::{self, known},
};

/// The body of an aggregation of type `name`, `called` so in the request.
///
/// # Errors
///
/// OpenSearch's parse errors for the body.
pub fn body(name: &str, called: &str, node: &Node) -> Result<(AggKind, Source), IndexError> {
    let Some(fields) = node.fields() else {
        let why = if is_known(name) {
            let token = node.token();
            format!("Expected [START_OBJECT] under [{name}], but got a [{token}] in [{called}]")
        } else {
            return Err(unknown_type(name, node.pos));
        };
        return Err(IndexError::parsing(why, node.pos));
    };
    if name == "weighted_avg" {
        return super::weighted::parse(node);
    }
    let mut source = Source::default();
    let mut rest = Vec::new();
    for field in fields {
        match field.name.as_str() {
            "field" => source.field = Some(text(name, field)?),
            "missing" if name != TEXT => source.missing = Some(missing(name, field)?),
            "value_type" | "valueType" if name != TEXT => {
                source.value_type = Some(ValueType::parse(name, field)?);
            }
            "format" if formats(name) => source.format = Some(text(name, field)?),
            _ => rest.push(field),
        }
    }
    let kind = match name {
        "missing" => {
            only(name, &rest, &[])?;
            AggKind::Missing
        }
        "cardinality" => cardinality(&rest)?,
        "terms" => super::terms::parse(&rest)?,
        "histogram" => histogram::parse(&rest)?,
        "date_histogram" => histogram::parse_dates(&rest)?,
        "range" => range("range", &rest)?,
        "date_range" => range("date_range", &rest)?,
        "ip_range" => super::ip_range::parse(&rest)?,
        "geohash_grid" => super::grid::parse(Grid::Geohash, called, &rest)?,
        "geotile_grid" => super::grid::parse(Grid::Tile, called, &rest)?,
        "geohex_grid" => super::grid::parse(Grid::Hexagon, called, &rest)?,
        "auto_date_histogram" => super::auto_dates::parse(called, &rest)?,
        "variable_width_histogram" => super::varied::parse(called, &rest)?,
        _ if significant::is(name) => significant::parse(name, called, &rest)?,
        DIVERSIFIED => super::sample::diversified(called, &rest)?,
        "rare_terms" => super::rare_terms::parse(called, &rest)?,
        "geo_distance" => super::geo_distance::parse(called, &rest)?,
        "extended_stats" => {
            for field in &rest {
                match field.name.as_str() {
                    "sigma" => {
                        let sigma = number("extended_stats", field)?;
                        if sigma < 0.0 {
                            return Err(IndexError::illegal_argument(format!(
                                "[sigma] must be greater than or equal to 0. Found [{sigma}] in [extended_stats]"
                            )));
                        }
                        source.sigma = Some(sigma);
                    }
                    _ => return Err(unknown("extended_stats", field)),
                }
            }
            AggKind::Metric(Metric::ExtendedStats)
        }
        _ => match Metric::named(name) {
            Some(metric) => {
                only(name, &rest, &[])?;
                AggKind::Metric(metric)
            }
            None => match super::digests::parse(name, called, &rest)? {
                Some(kind) => kind,
                None => super::points::parse(name, &rest)?
                    .ok_or_else(|| unknown_type(name, node.pos))?,
            },
        },
    };
    if source.field.is_none() {
        let known = match kind {
            _ if name == TEXT => "field",
            AggKind::GeoBounds { .. } | AggKind::IpRange(_) | AggKind::Grid(_) => "field",
            _ => "field, script",
        };
        return Err(IndexError::illegal_argument(format!(
            "Required one of fields [{known}], but none were specified. "
        )));
    }
    Ok((kind, source))
}

/// Whether `name` is a type that [`body`] reads.
fn is_known(name: &str) -> bool {
    const KNOWN: [&str; 25] = [
        "auto_date_histogram",
        "cardinality",
        "date_histogram",
        "date_range",
        DIVERSIFIED,
        "extended_stats",
        "geo_bounds",
        "geo_centroid",
        "geo_distance",
        "geohash_grid",
        "geohex_grid",
        "geotile_grid",
        "histogram",
        "ip_range",
        "median_absolute_deviation",
        "missing",
        "percentile_ranks",
        "percentiles",
        "range",
        "rare_terms",
        "stats",
        "terms",
        "value_count",
        "variable_width_histogram",
        "weighted_avg",
    ];
    KNOWN.contains(&name) || significant::is(name) || Metric::named(name).is_some()
}

/// Whether an aggregation of type `name` takes a `format`.
fn formats(name: &str) -> bool {
    !matches!(
        name,
        "cardinality"
            | DIVERSIFIED
            | TEXT
            | "geo_bounds"
            | "geo_centroid"
            | "geo_distance"
            | "geohash_grid"
            | "geohex_grid"
            | "geotile_grid"
            | "ip_range"
    )
}

/// The `missing` value: a text, a number or a boolean.
fn missing(agg: &str, field: &Field) -> Result<Value, IndexError> {
    match field.value.kind {
        Kind::Object(_) | Kind::Array(_) => Err(mistyped(agg, field)),
        _ => Ok(field.value.to_value()),
    }
}

/// Refuses any field of `fields` not in `allowed`.
pub(super) fn only(agg: &str, fields: &[&Field], allowed: &[&str]) -> Result<(), IndexError> {
    match fields
        .iter()
        .find(|field| !allowed.contains(&field.name.as_str()))
    {
        Some(field) => Err(unknown(agg, field)),
        None => Ok(()),
    }
}

fn unknown_type(name: &str, pos: Pos) -> IndexError {
    suggest::unregistered(
        "Unknown aggregation type",
        name,
        pos,
        &known::aggregations(),
    )
}

pub(super) fn unknown(agg: &str, field: &Field) -> IndexError {
    let known = known::aggregation(agg);
    if known.is_empty() {
        return suggest::unknown_field(agg, field);
    }
    suggest::unknown_among(agg, field, &known)
}

pub(super) fn invalid(agg: &str, field: &Field) -> IndexError {
    IndexError::x_content(
        field.value.pos,
        agg,
        &format!("failed to parse field [{}]", field.name),
        None,
    )
}

/// `field` of `agg` refused at `pos` for `cause`.
pub(super) fn refused(agg: &str, field: &Field, pos: Pos, cause: IndexError) -> IndexError {
    let what = format!("failed to parse field [{}]", field.name);
    IndexError::x_content(pos, agg, &what, Some(cause))
}

/// `field` of `agg` refused for what stands at `pos` in it, which OpenSearch names as the root of the error.
pub(super) fn invalid_at(agg: &str, field: &Field, pos: Pos, why: String) -> IndexError {
    let cause = IndexError::parsing(why, pos);
    refused(agg, field, pos, cause)
}

/// The items of `field`, a list of objects or one object.
pub(super) fn objects<'a>(agg: &str, field: &'a Field) -> Result<&'a [Node], IndexError> {
    match &field.value.kind {
        Kind::Array(items) => Ok(items),
        Kind::Object(_) => Ok(std::slice::from_ref(&field.value)),
        _ => Err(mistyped(agg, field)),
    }
}

/// `field` of `agg` refused for what is wrong with `part` inside it.
pub(super) fn invalid_in(agg: &str, field: &Field, part: &Field, cause: IndexError) -> IndexError {
    refused(agg, field, part.value.pos, cause)
}

/// `field` of `agg` refused for a value of another type than its own.
pub(super) fn mistyped(agg: &str, field: &Field) -> IndexError {
    let (name, token) = (&field.name, field.value.token());
    IndexError::x_content(
        field.value.pos,
        agg,
        &format!("{name} doesn't support values of type: {token}"),
        None,
    )
}

pub(super) fn text(agg: &str, field: &Field) -> Result<String, IndexError> {
    let text = field.value.as_str().map(str::to_owned);
    text.ok_or_else(|| mistyped(agg, field))
}

pub(super) fn number(agg: &str, field: &Field) -> Result<f64, IndexError> {
    let value = match &field.value.kind {
        Kind::Number(number) => number.as_f64(),
        Kind::String(text) => text.parse().ok(),
        _ => None,
    };
    value.ok_or_else(|| invalid(agg, field))
}

pub(super) fn whole(agg: &str, field: &Field, min: u64) -> Result<u64, IndexError> {
    let value = match &field.value.kind {
        Kind::Number(number) => number.as_u64(),
        Kind::String(text) => text.parse().ok(),
        _ => None,
    };
    value
        .filter(|value| *value >= min)
        .ok_or_else(|| invalid(agg, field))
}

pub(super) fn flag(agg: &str, field: &Field) -> Result<bool, IndexError> {
    match &field.value.kind {
        Kind::Bool(value) => Ok(*value),
        Kind::String(text) if text == "true" || text == "false" => Ok(text == "true"),
        Kind::String(text) => {
            let why =
                format!("Failed to parse value [{text}] as only [true] or [false] are allowed.");
            let cause = IndexError::illegal_argument(why);
            Err(refused(agg, field, field.value.pos, cause))
        }
        _ => Err(mistyped(agg, field)),
    }
}

/// `precision_threshold`: OpenSearch's default when absent, refused below 0.
fn cardinality(fields: &[&Field]) -> Result<AggKind, IndexError> {
    only("cardinality", fields, &["precision_threshold"])?;
    let threshold = match fields.first() {
        Some(field) => whole("cardinality", field, 0)?,
        None => super::distinct::DEFAULT_THRESHOLD,
    };
    Ok(AggKind::Cardinality {
        precision: super::distinct::precision(threshold),
    })
}

pub(super) fn calendar(unit: &str) -> Option<Calendar> {
    Some(match unit {
        "minute" | "1m" => Calendar::Minute,
        "hour" | "1h" => Calendar::Hour,
        "day" | "1d" => Calendar::Day,
        "week" | "1w" => Calendar::Week,
        "month" | "1M" => Calendar::Month,
        "quarter" | "1q" => Calendar::Quarter,
        "year" | "1y" => Calendar::Year,
        _ => return None,
    })
}

/// The milliseconds of a derivative's `unit`: a calendar unit's average length, as `java.time` gives it, or a
/// fixed span.
pub(super) fn unit_millis(unit: &str) -> Option<f64> {
    const DAY: f64 = 86_400_000.0;
    const YEAR: f64 = 31_556_952_000.0;
    Some(match calendar(unit) {
        Some(Calendar::Minute) => 60_000.0,
        Some(Calendar::Hour) => 3_600_000.0,
        Some(Calendar::Day) => DAY,
        Some(Calendar::Week) => 7.0 * DAY,
        Some(Calendar::Month) => YEAR / 12.0,
        Some(Calendar::Quarter) => YEAR / 4.0,
        Some(Calendar::Year) => YEAR,
        None if unit == "second" => 1000.0,
        None => super::values::to_f64(fixed(unit)?),
    })
}

/// A fixed interval such as `12h` in milliseconds.
pub(super) fn fixed(span: &str) -> Option<i64> {
    let digits = span.find(|c: char| !c.is_ascii_digit())?;
    let (count, unit) = span.split_at(digits);
    let unit = match unit {
        "ms" => 1,
        "s" => 1000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    count
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)?
        .checked_mul(unit)
}

/// `range`, or `date_range` (`name`), which also takes a `time_zone`.
fn range(name: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut ranges = Vec::new();
    let mut keyed = false;
    let mut dates = (name == "date_range").then(super::zone::Zone::default);
    for field in fields {
        match field.name.as_str() {
            "ranges" => {
                let Kind::Array(items) = &field.value.kind else {
                    return Err(invalid(name, field));
                };
                for item in items {
                    let mut spec = RangeSpec::default();
                    for part in item.fields().ok_or_else(|| invalid(name, field))? {
                        match part.name.as_str() {
                            "key" => spec.key = Some(text(name, part)?),
                            "from" => {
                                spec.from = Some(part.value.to_value()).filter(|v| !v.is_null());
                            }
                            "to" => spec.to = Some(part.value.to_value()).filter(|v| !v.is_null()),
                            _ => return Err(unknown(name, part)),
                        }
                    }
                    ranges.push(spec);
                }
            }
            "keyed" => keyed = flag(name, field)?,
            "time_zone" if dates.is_some() => {
                dates = Some(super::zone::Zone::of_agg(name, field)?);
            }
            _ => return Err(unknown(name, field)),
        }
    }
    Ok(AggKind::Range {
        ranges,
        keyed,
        dates,
    })
}

#[cfg(test)]
mod tests;
