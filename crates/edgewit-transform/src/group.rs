//! What a transform groups documents by: the values of a field, or ranges of numbers or of time.

use edgewit_core::{date_render, fields, mapping::FieldType};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Map, Value, json};

use crate::{Refusal, schedule};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

/// The calendar units, each with the most milliseconds that one has: a day may have 25 hours.
const CALENDAR: [(&[&str], i64); 8] = [
    (&["1m", "minute"], 60_000),
    (&["1h", "hour"], HOUR),
    (&["1d", "day"], DAY + HOUR),
    (&["1w", "week"], 7 * DAY + HOUR),
    (&["1M", "month"], 31 * DAY + HOUR),
    (&["1q", "quarter"], 92 * DAY + HOUR),
    (&["1y", "year"], 366 * DAY + HOUR),
    (&["1s", "second"], 1000),
];

/// The units of a fixed interval in milliseconds, the longer names first.
const FIXED: [(&str, i64); 5] = [
    ("ms", 1),
    ("s", 1000),
    ("m", 60_000),
    ("h", HOUR),
    ("d", DAY),
];

/// How much wider the range of a bucket is searched, as in OpenSearch: small intervals are not exact.
const ERROR: f64 = 0.000_05;

#[derive(Debug, Clone)]
pub struct Group {
    /// The field of the source index.
    pub source: String,
    /// The field of the target index.
    pub target: String,
    pub kind: Kind,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Terms,
    Histogram(f64),
    Dates(Dates),
}

#[derive(Debug, Clone)]
pub struct Dates {
    /// `fixed_interval` or `calendar_interval`.
    interval_kind: &'static str,
    interval: String,
    timezone: String,
    zone: TimeZone,
    format: Option<String>,
}

impl Group {
    /// An entry of `groups`.
    ///
    /// # Errors
    ///
    /// It has another kind or unknown fields, or lacks one.
    pub fn parse(value: &Value) -> Result<Self, Refusal> {
        let entry = value.as_object().and_then(|kinds| kinds.iter().next_back());
        let (kind, value) = entry.ok_or_else(|| Refusal::bad("Dimension cannot be null"))?;
        let (known, place, verb): (&[&str], _, _) = match kind.as_str() {
            "terms" => (&[], "terms dimension.", "cannot"),
            "histogram" => (&["interval"], "histogram dimension.", "must not"),
            "date_histogram" => (
                &["fixed_interval", "calendar_interval", "timezone", "format"],
                "date histogram",
                "must not",
            ),
            _ => {
                return Err(Refusal::bad(format!(
                    "Invalid dimension type [{kind}] found in dimensions"
                )));
            }
        };
        let empty = Map::new();
        let fields = value.as_object().unwrap_or(&empty);
        let is_known =
            |key: &str| ["source_field", "target_field"].contains(&key) || known.contains(&key);
        if let Some(key) = fields.keys().find(|key| !is_known(key)) {
            return Err(Refusal::bad(format!(
                "Invalid field [{key}] found in {place}"
            )));
        }
        let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_owned);
        let source = text("source_field")
            .ok_or_else(|| Refusal::bad(format!("Source field {verb} be null")))?;
        let target = text("target_field").unwrap_or_else(|| source.clone());
        if source.is_empty() || target.is_empty() {
            return Err(Refusal::bad("Source and target field must not be empty"));
        }
        let kind = match kind.as_str() {
            "terms" => Kind::Terms,
            "histogram" => Kind::Histogram(width(fields.get("interval"))?),
            _ => Kind::Dates(Dates::parse(&text)?),
        };
        Ok(Self {
            source,
            target,
            kind,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let mut fields = json!({"source_field": self.source, "target_field": self.target});
        match &self.kind {
            Kind::Terms => {}
            Kind::Histogram(interval) => fields["interval"] = json!(interval),
            Kind::Dates(dates) => {
                fields[dates.interval_kind] = json!(dates.interval);
                fields["timezone"] = json!(dates.timezone);
                fields["format"] = json!(dates.format);
            }
        }
        json!({ self.name(): fields })
    }

    /// The name of its kind.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Terms => "terms",
            Kind::Histogram(_) => "histogram",
            Kind::Dates(_) => "date_histogram",
        }
    }

    /// Whether documents can be grouped by a field of this type.
    #[must_use]
    pub fn fits(&self, field: &FieldType) -> bool {
        match self.kind {
            Kind::Terms => !matches!(field, FieldType::Text(_)),
            Kind::Histogram(_) => fields::is_number(field),
            Kind::Dates(_) => matches!(field, FieldType::Date(_)),
        }
    }

    /// The source of a composite aggregation that finds its buckets. Those of time have the time they begin at, without
    /// the format: [`Group::shown`] writes it.
    #[must_use]
    pub fn composite(&self) -> Value {
        let mut source = json!({"field": self.source, "missing_bucket": true});
        match &self.kind {
            Kind::Terms => {}
            Kind::Histogram(interval) => source["interval"] = json!(interval),
            Kind::Dates(dates) => {
                source[dates.interval_kind] = json!(dates.interval);
                source["time_zone"] = json!(dates.timezone);
            }
        }
        json!({ &self.target: { self.name(): source } })
    }

    /// The bucket `key` as the target document has it.
    #[must_use]
    pub fn shown(&self, key: &Value) -> Value {
        let Kind::Dates(Dates {
            format: Some(format),
            zone,
            ..
        }) = &self.kind
        else {
            return key.clone();
        };
        let at = key
            .as_i64()
            .and_then(|key| Timestamp::from_millisecond(key).ok());
        at.map_or(Value::Null, |at| {
            let offset = i64::from(zone.to_offset(at).seconds()) * 1000;
            json!(date_render::render_at(format, at.as_millisecond(), offset))
        })
    }

    /// A clause for a `bool` query that finds at least the documents of the bucket `key`, and which kind of clause it
    /// is. `is_date` says that the field holds times.
    #[must_use]
    pub fn query(&self, key: &Value, is_date: bool) -> (&'static str, Value) {
        let range = |range: Value| ("filter", json!({"range": {&self.source: range}}));
        let times = |start: i64, length: i64| {
            let end = start.saturating_add(length);
            range(json!({"gte": start, "lt": end, "format": "epoch_millis"}))
        };
        match (&self.kind, key.as_i64(), key.as_f64()) {
            _ if key.is_null() => ("must_not", json!({"exists": {"field": self.source}})),
            (Kind::Dates(dates), Some(key), _) => times(key, dates.length()),
            (Kind::Terms, Some(key), _) if is_date => times(key, 1),
            (Kind::Histogram(interval), _, Some(key)) => {
                range(json!({"gte": key - ERROR, "lte": key + interval + ERROR}))
            }
            _ => ("filter", json!({"term": {&self.source: {"value": key}}})),
        }
    }
}

impl Dates {
    fn parse(text: &dyn Fn(&str) -> Option<String>) -> Result<Self, Refusal> {
        let (interval_kind, interval) = match (text("fixed_interval"), text("calendar_interval")) {
            (Some(_), Some(_)) => {
                return Err(Refusal::bad(
                    "Can only specify a fixed or calendar interval",
                ));
            }
            (Some(fixed), None) => ("fixed_interval", fixed),
            (None, Some(calendar)) => ("calendar_interval", calendar),
            (None, None) => {
                return Err(Refusal::bad("Must specify a fixed or calendar interval"));
            }
        };
        let timezone = text("timezone").unwrap_or_else(|| "UTC".to_owned());
        let zone = schedule::zone(&timezone)?;
        let dates = Self {
            interval_kind,
            interval,
            timezone,
            zone,
            format: text("format"),
        };
        if dates.length() == 0 {
            return Err(Refusal::bad(format!(
                "The supplied interval [{}] could not be parsed as a {}.",
                dates.interval,
                interval_kind.replace('_', " ")
            )));
        }
        Ok(dates)
    }

    /// The most milliseconds that a bucket has; 0 for an interval that is none.
    fn length(&self) -> i64 {
        if self.interval_kind == "calendar_interval" {
            let found = CALENDAR
                .iter()
                .find(|(names, _)| names.contains(&self.interval.as_str()));
            return found.map_or(0, |(_, length)| *length);
        }
        let found = FIXED
            .iter()
            .find_map(|(unit, millis)| Some((self.interval.strip_suffix(unit)?, *millis)));
        found
            .and_then(|(count, millis)| count.parse::<u32>().ok().map(|count| (count, millis)))
            .map_or(0, |(count, millis)| i64::from(count) * millis)
    }
}

/// The `interval` of a histogram.
fn width(value: Option<&Value>) -> Result<f64, Refusal> {
    let value = value.ok_or_else(|| Refusal::bad("Interval field must not be null"))?;
    let number = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()));
    number
        .filter(|width| width.is_finite() && *width > 0.0)
        .ok_or_else(|| Refusal::bad("Interval must be a positive decimal"))
}

#[cfg(test)]
mod tests;
