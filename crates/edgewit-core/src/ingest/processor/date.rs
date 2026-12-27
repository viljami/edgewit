//! `date`: reads a date from a field with the first of its `formats` that matches, and writes it to `target_field`
//! (`@timestamp`) in `output_format`, in `timezone` (UTC). A format is `ISO8601`, `UNIX` (seconds), `UNIX_MS`, `TAI64N`
//! or one that a date field takes, read with the names of the `locale`. A date without a year is one of this year.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/date/>

use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    aggs::zone::Zone,
    date_format::{self, Fill, civil_from_days},
    date_render,
    error::IndexError,
    ingest::{config::Config, document::Document, java, mustache::Template},
    java_time::{Parsed, tag},
    moment::Moment,
    search::now,
};

const MILLIS_PER_DAY: i64 = 86_400_000;
const DEFAULT_OUTPUT: &str = "yyyy-MM-dd'T'HH:mm:ss.SSSXXX";

/// One input format.
#[derive(Debug)]
pub enum Format {
    Iso8601,
    Unix,
    UnixMs,
    Tai64n,
    /// One that a date field takes.
    Field(String),
}

#[derive(Debug)]
struct Date {
    field: String,
    target: String,
    formats: Vec<Format>,
    timezone: Option<Template>,
    locale: Option<Template>,
    output: String,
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
    let locale = config.opt_template("locale")?;
    let output = config
        .opt_string("output_format")?
        .unwrap_or_else(|| DEFAULT_OUTPUT.to_owned());
    check(config, "output_format", &output)?;
    Ok(Box::new(Date {
        field,
        target,
        formats,
        timezone,
        locale,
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
            _ => {
                check(config, option, &name)?;
                Format::Field(name)
            }
        });
    }
    Ok(formats)
}

/// `text`, read with the first of `formats` that reads it and the names of the locale `tag`, and the offset that its
/// date is in. A time without an offset is in `zone`; one with an offset stays in it unless there is no `zone`, which
/// moves it to UTC.
#[must_use]
pub fn read(
    formats: &[Format],
    text: &str,
    zone: Option<&Zone>,
    tag: &str,
) -> Option<(Moment, i64)> {
    let (parsed, nanos) = formats
        .iter()
        .find_map(|format| read_as(format, text, zone.is_some(), tag))?;
    let local = zone.unwrap_or(&Zone::UTC);
    let millis = match parsed {
        Parsed::Offset(millis, offset) if zone.is_some() => {
            return Some((Moment { millis, nanos }, offset));
        }
        Parsed::Offset(millis, _) | Parsed::Instant(millis) => millis,
        Parsed::Local(millis) => local.instant(millis, None),
    };
    Some((Moment { millis, nanos }, local.offset_at(millis)))
}

/// Refuses a `format` that a date field would not take.
///
/// # Errors
///
/// OpenSearch's `parse_exception`, with Edgewit's words.
fn check(config: &Config, option: &str, format: &str) -> Result<(), IndexError> {
    date_format::check(format).map_err(|_| {
        config.error(
            Some(option),
            format!("[{option}] the date pattern [{format}] is not supported by Edgewit"),
        )
    })
}

impl Step for Date {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let value = doc.get(&self.field)?;
        let text = java::to_string(value);
        let zone = match &self.timezone {
            Some(template) => {
                let id = template.render(doc);
                Some(Zone::parse(&id).ok_or_else(|| {
                    IndexError::illegal_argument(format!("Unknown time-zone ID: {id}"))
                })?)
            }
            None => None,
        };
        let unread = || IndexError::illegal_argument(format!("unable to parse date [{text}]"));
        let locale = self.locale.as_ref().map(|locale| locale.render(doc));
        let tag = tag(&locale.unwrap_or_default()).map_err(|_| unread())?;
        let (moment, offset) =
            read(&self.formats, &text, zone.as_ref(), &tag).ok_or_else(unread)?;
        let written = date_render::render_moment(&self.output, moment, &Zone::Fixed(offset));
        doc.set(&self.target, Value::String(written))?;
        Ok(Flow::Continue)
    }
}

/// `text` read with `format`, and the nanoseconds past its millisecond.
fn read_as(format: &Format, text: &str, has_zone: bool, tag: &str) -> Option<(Parsed, u32)> {
    let instant = |millis: i64| Some((Parsed::Instant(millis), 0));
    match format {
        Format::Iso8601 => {
            let read = date_format::read_exactly("iso8601", text, Fill::Start)?;
            let parsed = match read.parsed {
                Parsed::Offset(millis, _) => Parsed::Instant(millis),
                parsed => parsed,
            };
            Some((parsed, read.nanos))
        }
        Format::Unix => {
            let seconds: f64 = text.trim().parse().ok()?;
            instant(format!("{:.0}", seconds * 1000.0).parse().ok()?)
        }
        Format::UnixMs => instant(text.trim().parse().ok()?),
        Format::Tai64n => instant(tai64n(text)?),
        Format::Field(format) => {
            let (year, _, _) = civil_from_days(now().div_euclid(MILLIS_PER_DAY));
            let format = date_format::with_locale(format, tag);
            let read = date_format::read_exactly(&format, text, Fill::Ingest { year, has_zone })?;
            Some((read.parsed, read.nanos))
        }
    }
}

/// A TAI64N label: 16 hex digits of seconds since 1970 plus 2^62, then 8 of nanoseconds.
fn tai64n(text: &str) -> Option<i64> {
    let hex = text.strip_prefix('@').unwrap_or(text);
    let seconds = i64::from_str_radix(hex.get(1..16)?, 16).ok()?;
    let nanos = i64::from_str_radix(hex.get(16..24)?, 16).ok()?;
    // TAI is 10 seconds ahead of UTC at the epoch of TAI64.
    Some((seconds - 10) * 1000 + nanos / 1_000_000)
}

#[cfg(test)]
mod tests;
