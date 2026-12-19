//! `date`: reads a date from a field with the first of its `formats` that matches, and writes it to `target_field`
//! (`@timestamp`) in `output_format`, in `timezone` (UTC). Formats are `ISO8601`, `UNIX` (seconds), `UNIX_MS`,
//! `TAI64N`, a built-in format name such as `strict_date_optional_time`, or a Java pattern.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/date/>

use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    aggs::zone::Zone,
    date_format::{self, Fill},
    error::IndexError,
    ingest::{
        config::Config,
        document::Document,
        java,
        java_time::{Parsed, Pattern},
        mustache::Template,
    },
};

const DEFAULT_OUTPUT: &str = "yyyy-MM-dd'T'HH:mm:ss.SSSXXX";

/// One input format.
#[derive(Debug)]
pub enum Format {
    Iso8601,
    Unix,
    UnixMs,
    Tai64n,
    /// A built-in format name that a field mapping takes.
    Named(String),
    Pattern(Pattern),
}

#[derive(Debug)]
struct Date {
    field: String,
    target: String,
    formats: Vec<Format>,
    timezone: Option<Template>,
    output: Pattern,
}

/// Parses `date`: `field`, `formats`, `target_field`, `timezone`, `locale`, `output_format`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, and a 400 for a pattern Edgewit does not read.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| "@timestamp".to_owned());
    let names = match config.take("formats") {
        None => return Err(config.error(Some("formats"), "[formats] required property is missing")),
        Some(Value::Array(items)) => items,
        Some(other) => {
            return Err(config.error(
                Some("formats"),
                format!(
                    "[formats] property isn't a list, but of type [{}]",
                    java::type_name(&other)
                ),
            ));
        }
    };
    let formats = formats(config, "formats", &names)?;
    let timezone = config.opt_template("timezone")?;
    // Names of months and days are read in English, whatever the `locale`.
    config.opt_string("locale")?;
    let output = config
        .opt_string("output_format")?
        .unwrap_or_else(|| DEFAULT_OUTPUT.to_owned());
    let output =
        Pattern::new(&output).ok_or_else(|| unsupported(config, "output_format", &output))?;
    Ok(Box::new(Date {
        field,
        target,
        formats,
        timezone,
        output,
    }))
}

/// The input formats `names` of the option `option`.
///
/// # Errors
///
/// A 400 for a pattern Edgewit does not read.
pub fn formats(config: &Config, option: &str, names: &[Value]) -> Result<Vec<Format>, IndexError> {
    let mut formats = Vec::new();
    for name in names {
        let name = java::to_string(name);
        formats.push(match name.as_str() {
            "ISO8601" => Format::Iso8601,
            "UNIX" => Format::Unix,
            "UNIX_MS" => Format::UnixMs,
            "TAI64N" => Format::Tai64n,
            "strict_date_optional_time"
            | "date_optional_time"
            | "strict_date_time"
            | "epoch_millis"
            | "epoch_second" => Format::Named(name),
            pattern => Format::Pattern(
                Pattern::new(pattern).ok_or_else(|| unsupported(config, option, pattern))?,
            ),
        });
    }
    Ok(formats)
}

/// `text` in epoch milliseconds, read with the first of `formats` that reads it; a time without an offset is in
/// `zone`.
#[must_use]
pub fn millis(formats: &[Format], text: &str, zone: &Zone) -> Option<i64> {
    zoned(formats, text, zone).map(|(millis, _)| millis)
}

/// `text` as [`millis`] reads it, and the offset its date is in: the one a pattern read, else `zone`'s.
#[must_use]
pub fn zoned(formats: &[Format], text: &str, zone: &Zone) -> Option<(i64, i64)> {
    let millis = match formats.iter().find_map(|format| read(format, text))? {
        Parsed::Offset(millis, offset) => return Some((millis, offset)),
        Parsed::Instant(millis) => millis,
        Parsed::Local(local) => zone.to_utc(local),
    };
    Some((millis, zone.offset_at(millis)))
}

fn unsupported(config: &Config, name: &str, pattern: &str) -> IndexError {
    config.error(
        Some(name),
        format!("[{name}] the date pattern [{pattern}] is not supported by Edgewit"),
    )
}

impl Step for Date {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let value = doc.get(&self.field)?;
        let text = java::to_string(value);
        let zone = match &self.timezone {
            Some(template) => {
                let id = template.render(doc);
                Zone::parse(&id).ok_or_else(|| {
                    IndexError::illegal_argument(format!("Unknown time-zone ID: {id}"))
                })?
            }
            None => Zone::UTC,
        };
        let millis = millis(&self.formats, &text, &zone).ok_or_else(|| {
            IndexError::illegal_argument(format!("unable to parse date [{text}]"))
        })?;
        let written = self.output.format(millis, zone.offset_at(millis));
        doc.set(&self.target, Value::String(written))?;
        Ok(Flow::Continue)
    }
}

/// `text` read with `format`.
fn read(format: &Format, text: &str) -> Option<Parsed> {
    match format {
        Format::Iso8601 => iso8601(text),
        Format::Unix => {
            let seconds: f64 = text.trim().parse().ok()?;
            let millis = format!("{:.0}", seconds * 1000.0).parse().ok()?;
            Some(Parsed::Instant(millis))
        }
        Format::UnixMs => text.trim().parse().ok().map(Parsed::Instant),
        Format::Tai64n => tai64n(text),
        Format::Named(name) => iso8601(text)
            .filter(|_| name.contains("date"))
            .or_else(|| date_format::parse(name, text, Fill::Start).map(Parsed::Instant)),
        Format::Pattern(pattern) => pattern.parse(text),
    }
}

/// An ISO 8601 date, with or without a time and an offset.
fn iso8601(text: &str) -> Option<Parsed> {
    if let Ok(instant) = text.parse::<jiff::Timestamp>() {
        return Some(Parsed::Instant(instant.as_millisecond()));
    }
    let civil = text.parse::<jiff::civil::DateTime>().ok().or_else(|| {
        text.parse::<jiff::civil::Date>()
            .ok()
            .map(|date| date.to_datetime(jiff::civil::Time::midnight()))
    })?;
    let utc = jiff::tz::TimeZone::UTC.to_timestamp(civil).ok()?;
    Some(Parsed::Local(utc.as_millisecond()))
}

/// A TAI64N label: 16 hex digits of seconds since 1970 plus 2^62, then 8 of nanoseconds.
fn tai64n(text: &str) -> Option<Parsed> {
    let hex = text.strip_prefix('@').unwrap_or(text);
    let seconds = i64::from_str_radix(hex.get(1..16)?, 16).ok()?;
    let nanos = i64::from_str_radix(hex.get(16..24)?, 16).ok()?;
    // TAI is 10 seconds ahead of UTC at the epoch of TAI64.
    Some(Parsed::Instant((seconds - 10) * 1000 + nanos / 1_000_000))
}

#[cfg(test)]
mod tests;
