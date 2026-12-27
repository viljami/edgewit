//! The cron schedule of OpenSearch's job scheduler: `{"expression", "timezone", "schedule_delay"}`.

use jiff::{fmt::temporal::DateTimeParser, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Cron;
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::{
        given::{self, object},
        params::text,
    },
};

/// The times that a cron expression names in a time zone, each `delay` milliseconds later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Times {
    pub expression: String,
    pub timezone: String,
    pub delay: Option<i64>,
}

impl Times {
    /// Reads the value of `cron`.
    ///
    /// # Errors
    ///
    /// OpenSearch's messages, for an expression or a time zone that cannot be used too.
    pub fn read(node: &Node) -> Result<Self, IndexError> {
        let invalid = |why: String| IndexError::illegal_argument(why);
        if matches!(node.kind, Kind::Array(_)) {
            return Err(invalid("Unknown cron field cron".to_owned()));
        }
        let (mut expression, mut timezone, mut delay) = (None, None, None);
        for field in object(node)? {
            match field.name.as_str() {
                "expression" => expression = Some(text(&field.value)?),
                "timezone" => timezone = Some(text(&field.value)?),
                "schedule_delay" => delay = Some(given::int(&field.value)?.into()),
                other => return Err(invalid(format!("Unknown cron field {other}"))),
            }
        }
        let missing = |why: &str| invalid(why.to_owned());
        let times = Self {
            expression: expression.ok_or_else(|| missing("Expression must not be null"))?,
            timezone: timezone.ok_or_else(|| missing("A cron schedule needs a timezone"))?,
            delay,
        };
        let parts = times.expression.split_whitespace().count();
        if parts != 5 {
            return Err(invalid(format!(
                "Cron expression contains {parts} parts but we expect one of [5]"
            )));
        }
        times.next_after(0).map_err(invalid)?;
        Ok(times)
    }

    /// The first of the times after `after_ms`.
    ///
    /// # Errors
    ///
    /// Why the expression or the time zone cannot be used.
    pub fn next_after(&self, after_ms: i64) -> Result<Option<i64>, String> {
        let cron = Cron::parse(&self.expression)?;
        let zone = TimeZone::get(&self.timezone)
            .or_else(|_| DateTimeParser::new().parse_time_zone(&self.timezone))
            .map_err(|_| format!("Unknown time-zone ID: {}", self.timezone))?;
        let delay = self.delay.unwrap_or_default();
        let next = cron.next_after(after_ms.saturating_sub(delay), &zone);
        Ok(next.map(|next| next.saturating_add(delay)))
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let mut cron = json!({"expression": self.expression, "timezone": self.timezone});
        if let Some(delay) = self.delay {
            cron["schedule_delay"] = json!(delay);
        }
        json!({"cron": cron})
    }
}
