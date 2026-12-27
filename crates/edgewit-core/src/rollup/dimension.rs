//! What a rollup job groups the documents of its source by.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::invalid;
use crate::{
    aggs::{
        calendar,
        request::{Calendar, Interval},
        zone::Zone,
    },
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    search::{
        given::{self, object},
        params::text,
    },
};

const EMPTY: &str = "Source and target field must not be empty";
const NO_SOURCE: &str = "Source field must not be null";

/// A dimension: its field in the source and, when it is another one, in the target.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    DateHistogram {
        source_field: String,
        /// `fixed_interval` or `calendar_interval`.
        interval_kind: String,
        /// As given: whether it can be used shows when the job runs.
        interval: String,
        /// The bucket width in milliseconds, 0 for one that varies: what a node from before release 25 reads.
        #[serde(default)]
        interval_ms: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_field: Option<String>,
        /// `None` for UTC.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timezone: Option<String>,
    },
    Terms {
        source_field: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_field: Option<String>,
    },
    Histogram {
        source_field: String,
        interval: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_field: Option<String>,
    },
}

impl Dimension {
    /// Reads one of the `dimensions`: the last one it has.
    pub(super) fn read(node: &Node) -> Result<Self, IndexError> {
        let mut dimension = None;
        for field in object(node)? {
            dimension = Some(match field.name.as_str() {
                "date_histogram" => dates(object(&field.value)?)?,
                "terms" => terms(object(&field.value)?)?,
                "histogram" => histogram(object(&field.value)?)?,
                other => {
                    let why = format!("Invalid dimension type [{other}] found in dimensions");
                    return Err(invalid(why));
                }
            });
        }
        dimension.ok_or_else(|| invalid("Dimension cannot be null"))
    }

    #[must_use]
    pub fn source_field(&self) -> &str {
        match self {
            Self::DateHistogram { source_field, .. }
            | Self::Terms { source_field, .. }
            | Self::Histogram { source_field, .. } => source_field,
        }
    }

    #[must_use]
    pub fn target_field(&self) -> &str {
        match self {
            Self::DateHistogram { target_field, .. }
            | Self::Terms { target_field, .. }
            | Self::Histogram { target_field, .. } => target_field
                .as_deref()
                .unwrap_or_else(|| self.source_field()),
        }
    }

    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::DateHistogram { .. } => "date_histogram",
            Self::Terms { .. } => "terms",
            Self::Histogram { .. } => "histogram",
        }
    }

    /// Its field in the documents of the target.
    #[must_use]
    pub fn path(&self) -> String {
        format!("{}.{}", self.target_field(), self.kind())
    }

    /// Whether a node from before release 25 can read it.
    pub(super) fn is_plain(&self) -> bool {
        match self {
            Self::DateHistogram {
                interval_ms,
                target_field,
                timezone,
                ..
            } => *interval_ms > 0 && target_field.is_none() && timezone.is_none(),
            Self::Terms { target_field, .. } | Self::Histogram { target_field, .. } => {
                target_field.is_none()
            }
        }
    }

    pub(super) fn render(&self) -> Value {
        let mut shown = json!({
            "source_field": self.source_field(),
            "target_field": self.target_field(),
        });
        match self {
            Self::DateHistogram {
                interval_kind,
                interval,
                timezone,
                ..
            } => {
                shown[interval_kind] = json!(interval);
                shown["timezone"] = json!(timezone.as_deref().unwrap_or("UTC"));
                shown["format"] = Value::Null;
            }
            Self::Histogram { interval, .. } => shown["interval"] = json!(interval),
            Self::Terms { .. } => {}
        }
        json!({ self.kind(): shown })
    }
}

/// The fields every dimension has.
#[derive(Default)]
struct Fields {
    source: Option<String>,
    target: Option<String>,
}

impl Fields {
    /// Reads `field`; `false` when it is none of them.
    fn take(&mut self, field: &Field) -> Result<bool, IndexError> {
        match field.name.as_str() {
            "source_field" => self.source = Some(text(&field.value)?),
            "target_field" => self.target = Some(text(&field.value)?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The source field, and the target field when it is another one; `missing` without a source.
    fn read(self, missing: &str) -> Result<(String, Option<String>), IndexError> {
        let source = self.source.ok_or_else(|| invalid(missing))?;
        let target = self.target.filter(|target| *target != source);
        if source.is_empty() || target.as_deref() == Some("") {
            return Err(invalid(EMPTY));
        }
        Ok((source, target))
    }
}

fn terms(given: &[Field]) -> Result<Dimension, IndexError> {
    let mut fields = Fields::default();
    for field in given {
        if !fields.take(field)? {
            let why = format!("Invalid field [{}] found in terms dimension.", field.name);
            return Err(invalid(why));
        }
    }
    let (source_field, target_field) = fields.read("Source field cannot be null")?;
    Ok(Dimension::Terms {
        source_field,
        target_field,
    })
}

fn histogram(given: &[Field]) -> Result<Dimension, IndexError> {
    let (mut fields, mut interval) = (Fields::default(), None);
    for field in given {
        if field.name == "interval" {
            interval = Some(given::double(&field.value)?);
        } else if !fields.take(field)? {
            let why = format!(
                "Invalid field [{}] found in histogram dimension.",
                field.name
            );
            return Err(invalid(why));
        }
    }
    if fields.source.is_none() {
        return Err(invalid(NO_SOURCE));
    }
    let interval = interval.ok_or_else(|| invalid("Interval field must not be null"))?;
    let (source_field, target_field) = fields.read(NO_SOURCE)?;
    // An interval of `NaN` or without an end could not be stored.
    if interval <= 0.0 || !interval.is_finite() {
        return Err(invalid("Interval must be a positive decimal"));
    }
    Ok(Dimension::Histogram {
        source_field,
        interval,
        target_field,
    })
}

fn dates(given: &[Field]) -> Result<Dimension, IndexError> {
    let mut fields = Fields::default();
    let (mut fixed, mut calendar, mut timezone) = (None, None, None);
    for field in given {
        let value = &field.value;
        match field.name.as_str() {
            "fixed_interval" => fixed = Some(text(value)?),
            "calendar_interval" => calendar = Some(text(value)?),
            "timezone" => {
                let id = text(value)?;
                if Zone::parse(&id).is_none() {
                    return Err(invalid(format!("Unknown time-zone ID: {id}")));
                }
                timezone = Some(id).filter(|id| id != "UTC");
            }
            "format" => {
                if value.kind != Kind::Null {
                    let why = "mapping set to strict, dynamic introduction of [format] within [rollup.dimensions.date_histogram] is not allowed";
                    return Err(IndexError::of(
                        ErrorKind::StrictDynamicMappingException,
                        why,
                    ));
                }
            }
            _ if fields.take(field)? => {}
            other => {
                let why = format!("Invalid field [{other}] found in date histogram");
                return Err(invalid(why));
            }
        }
    }
    if fields.source.is_none() {
        return Err(invalid(NO_SOURCE));
    }
    let (interval_kind, interval) = match (fixed, calendar) {
        (Some(fixed), None) => ("fixed_interval", fixed),
        (None, Some(calendar)) => ("calendar_interval", calendar),
        (None, None) => return Err(invalid("Must specify a fixed or calendar interval")),
        (Some(_), Some(_)) => return Err(invalid("Can only specify a fixed or calendar interval")),
    };
    let (source_field, target_field) = fields.read(NO_SOURCE)?;
    let interval_ms = match calendar::parse(interval_kind, &interval) {
        Ok(Interval::Fixed(millis)) => millis,
        Ok(Interval::Calendar(Calendar::Minute)) => calendar::MINUTE,
        Ok(Interval::Calendar(Calendar::Hour)) => calendar::HOUR,
        Ok(Interval::Calendar(Calendar::Day)) => calendar::DAY,
        Ok(Interval::Calendar(Calendar::Week)) => 7 * calendar::DAY,
        _ => 0,
    };
    Ok(Dimension::DateHistogram {
        source_field,
        interval_kind: interval_kind.to_owned(),
        interval,
        interval_ms,
        target_field,
        timezone,
    })
}

#[cfg(test)]
mod tests;
