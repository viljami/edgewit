//! The body of one aggregation: its value source and its type's own parameters, with OpenSearch's
//! `x_content_parse_exception` for unknown or invalid ones.

use serde_json::Value;

use super::request::{AggKind, Calendar, Interval, Metric, Order, RangeSpec, Source};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
};

/// The body of an aggregation of type `name`.
///
/// # Errors
///
/// OpenSearch's parse errors for the body.
pub fn body(name: &str, node: &Node) -> Result<(AggKind, Source), IndexError> {
    let Some(fields) = node.fields() else {
        return Err(IndexError::parsing(
            format!("Unknown aggregation type [{name}]"),
            node.pos,
        ));
    };
    let mut source = Source::default();
    let mut rest = Vec::new();
    for field in fields {
        match field.name.as_str() {
            "field" => source.field = Some(text(name, field)?),
            "missing" => source.missing = Some(field.value.to_value()),
            "format" => source.format = Some(text(name, field)?),
            _ => rest.push(field),
        }
    }
    if let Some(kind) = super::pipeline::parse(name, &rest)? {
        return Ok((kind, source));
    }
    let kind = match name {
        "percentiles" => percentiles(&rest)?,
        "cardinality" => cardinality(&rest)?,
        "terms" => terms(&rest)?,
        "histogram" => histogram(&rest)?,
        "date_histogram" => date_histogram(&rest)?,
        "range" => range("range", &rest)?,
        "date_range" => range("date_range", &rest)?,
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
            None => {
                return Err(IndexError::parsing(
                    format!("Unknown aggregation type [{name}]"),
                    node.pos,
                ));
            }
        },
    };
    if source.field.is_none() {
        return Err(IndexError::illegal_argument(
            "Required one of fields [field, script], but none were specified. ",
        ));
    }
    Ok((kind, source))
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

pub(super) fn unknown(agg: &str, field: &Field) -> IndexError {
    IndexError::x_content(
        field.pos,
        agg,
        &format!("unknown field [{}]", field.name),
        None,
    )
}

pub(super) fn invalid(agg: &str, field: &Field) -> IndexError {
    IndexError::x_content(
        field.value.pos,
        agg,
        &format!("failed to parse field [{}]", field.name),
        None,
    )
}

pub(super) fn text(agg: &str, field: &Field) -> Result<String, IndexError> {
    field
        .value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid(agg, field))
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

fn flag(agg: &str, field: &Field) -> Result<bool, IndexError> {
    match &field.value.kind {
        Kind::Bool(value) => Ok(*value),
        Kind::String(text) if text == "true" || text == "false" => Ok(text == "true"),
        _ => Err(invalid(agg, field)),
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

/// OpenSearch's default percents.
const PERCENTS: [f64; 7] = [1.0, 5.0, 25.0, 50.0, 75.0, 95.0, 99.0];

fn percentiles(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut percents = PERCENTS.to_vec();
    let mut keyed = true;
    for field in fields {
        match field.name.as_str() {
            "percents" => {
                let Kind::Array(items) = &field.value.kind else {
                    return Err(invalid("percentiles", field));
                };
                percents = items
                    .iter()
                    .map(|item| match &item.kind {
                        Kind::Number(number) => number.as_f64(),
                        Kind::String(text) => text.trim().parse().ok(),
                        _ => None,
                    })
                    .collect::<Option<Vec<f64>>>()
                    .ok_or_else(|| invalid("percentiles", field))?;
                if percents.iter().any(|p| !(0.0..=100.0).contains(p)) {
                    return Err(IndexError::of(
                        ErrorKind::XContentParseException,
                        "Failed to build [percentiles] after last required field arrived",
                    ));
                }
            }
            "keyed" => keyed = flag("percentiles", field)?,
            "tdigest" => {}
            _ => return Err(unknown("percentiles", field)),
        }
    }
    Ok(AggKind::Percentiles { percents, keyed })
}

fn terms(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut size = 10;
    let mut min_doc_count = 1;
    let mut order = vec![Order::Count { ascending: false }];
    for field in fields {
        match field.name.as_str() {
            "size" => size = usize::try_from(whole("terms", field, 1)?).unwrap_or(usize::MAX),
            "min_doc_count" => min_doc_count = whole("terms", field, 0)?,
            "order" => order = orders(field)?,
            "shard_size" => {}
            _ => return Err(unknown("terms", field)),
        }
    }
    Ok(AggKind::Terms {
        size,
        min_doc_count,
        order,
    })
}

/// The `order` of a `terms` or `multi_terms`: one entry, or an array of them.
///
/// # Errors
///
/// `x_content_parse_exception` for a direction other than `asc` or `desc`.
pub fn orders(field: &Field) -> Result<Vec<Order>, IndexError> {
    let entries: Vec<&Field> = match &field.value.kind {
        Kind::Object(entries) => entries.iter().collect(),
        Kind::Array(items) => items.iter().filter_map(Node::fields).flatten().collect(),
        _ => return Err(invalid("terms", field)),
    };
    entries
        .into_iter()
        .map(|entry| {
            let ascending = match entry.value.as_str().map(str::to_ascii_lowercase).as_deref() {
                Some("asc") => true,
                Some("desc") => false,
                _ => return Err(invalid("terms", field)),
            };
            Ok(match entry.name.as_str() {
                "_key" | "_term" => Order::Key { ascending },
                "_count" => Order::Count { ascending },
                path => Order::Metric {
                    path: path.to_owned(),
                    ascending,
                },
            })
        })
        .collect()
}

fn bounds(agg: &str, field: &Field) -> Result<(Value, Value), IndexError> {
    let mut min = Value::Null;
    let mut max = Value::Null;
    for bound in field.value.fields().ok_or_else(|| invalid(agg, field))? {
        match bound.name.as_str() {
            "min" => min = bound.value.to_value(),
            "max" => max = bound.value.to_value(),
            _ => return Err(unknown(agg, bound)),
        }
    }
    Ok((min, max))
}

fn histogram(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut interval = 0.0;
    let mut offset = 0.0;
    let mut min_doc_count = 0;
    let mut extended = None;
    let mut keyed = false;
    for field in fields {
        match field.name.as_str() {
            "interval" => {
                interval = number("histogram", field)?;
                if interval <= 0.0 {
                    return Err(invalid("histogram", field));
                }
            }
            "offset" => offset = number("histogram", field)?,
            "min_doc_count" => min_doc_count = whole("histogram", field, 0)?,
            "extended_bounds" => extended = Some(bounds("histogram", field)?),
            "keyed" => keyed = flag("histogram", field)?,
            _ => return Err(unknown("histogram", field)),
        }
    }
    Ok(AggKind::Histogram {
        interval,
        offset,
        min_doc_count,
        bounds: extended,
        keyed,
    })
}

fn date_histogram(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut interval = None;
    let mut zone = super::zone::Zone::UTC;
    let mut min_doc_count = 0;
    let mut extended = None;
    let mut keyed = false;
    for field in fields {
        match field.name.as_str() {
            "calendar_interval" => {
                let unit = text("date_histogram", field)?;
                interval = Some(Interval::Calendar(
                    calendar(&unit).ok_or_else(|| invalid("date_histogram", field))?,
                ));
            }
            "fixed_interval" => {
                let span = text("date_histogram", field)?;
                interval = Some(Interval::Fixed(
                    fixed(&span).ok_or_else(|| invalid("date_histogram", field))?,
                ));
            }
            // Deprecated in OpenSearch but still accepted, and what Grafana sends: a calendar unit is a calendar
            // interval, any other span a fixed one, and a number milliseconds.
            "interval" => interval = Some(legacy_interval(field)?),
            "min_doc_count" => min_doc_count = whole("date_histogram", field, 0)?,
            "extended_bounds" => extended = Some(bounds("date_histogram", field)?),
            "keyed" => keyed = flag("date_histogram", field)?,
            "time_zone" => {
                let id = text("date_histogram", field)?;
                zone = super::zone::Zone::parse(&id).ok_or_else(|| {
                    IndexError::illegal_argument(format!("Unknown time-zone ID: {id}"))
                })?;
            }
            _ => return Err(unknown("date_histogram", field)),
        }
    }
    Ok(AggKind::DateHistogram {
        interval,
        zone,
        min_doc_count,
        bounds: extended,
        keyed,
    })
}

fn legacy_interval(field: &Field) -> Result<Interval, IndexError> {
    if let Some(millis) = field.value.to_value().as_i64() {
        return (millis > 0)
            .then_some(Interval::Fixed(millis))
            .ok_or_else(|| invalid("date_histogram", field));
    }
    let span = text("date_histogram", field)?;
    calendar(&span)
        .map(Interval::Calendar)
        .or_else(|| fixed(&span).map(Interval::Fixed))
        .ok_or_else(|| invalid("date_histogram", field))
}

fn calendar(unit: &str) -> Option<Calendar> {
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
fn fixed(span: &str) -> Option<i64> {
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
                let id = text(name, field)?;
                dates = Some(super::zone::Zone::parse(&id).ok_or_else(|| invalid(name, field))?);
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
