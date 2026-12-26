//! `{"period": {"interval": 10, "unit": "Minutes"}}`, how the plugin writes times.

use serde_json::{Value, json};

use crate::{Refusal, fields::Fields};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Seconds,
    Minutes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub interval: i64,
    pub unit: Unit,
}

impl Period {
    #[must_use]
    pub const fn minutes(interval: i64) -> Self {
        Self {
            interval,
            unit: Unit::Minutes,
        }
    }

    #[must_use]
    pub const fn seconds(interval: i64) -> Self {
        Self {
            interval,
            unit: Unit::Seconds,
        }
    }

    /// The period in `value`, the `part` that says `what`.
    ///
    /// # Errors
    ///
    /// It is something else, or negative.
    pub(crate) fn parse(value: &Value, part: &'static str, what: &str) -> Result<Self, Refusal> {
        let Some(period) = Fields::of(value, part)?.get("period") else {
            return Err(Refusal::bad("Find no schedule definition"));
        };
        let period = Fields::of(period, "period")?;
        let interval = period.whole("interval")?.unwrap_or(0);
        if interval < 0 {
            return Err(Refusal::issue(
                part,
                format!("{what} must be a positive integer"),
            ));
        }
        let unit = period.text("unit")?;
        let unit = match unit.as_ref().map(|unit| unit.to_uppercase()).as_deref() {
            Some("SECONDS") => Unit::Seconds,
            Some("MINUTES") => Unit::Minutes,
            _ => {
                let unit = unit.unwrap_or_else(|| "null".into());
                return Err(Refusal::bad(format!("Time unit {unit} is not supported")));
            }
        };
        Ok(Self { interval, unit })
    }

    #[must_use]
    pub const fn millis(self) -> i64 {
        match self.unit {
            Unit::Seconds => self.interval.saturating_mul(1000),
            Unit::Minutes => self.interval.saturating_mul(60_000),
        }
    }

    #[must_use]
    pub fn render(self) -> Value {
        json!({"period": {"interval": self.interval, "unit": self.unit_name()}})
    }

    #[must_use]
    pub const fn unit_name(self) -> &'static str {
        match self.unit {
            Unit::Seconds => "Seconds",
            Unit::Minutes => "Minutes",
        }
    }
}

impl std::fmt::Display for Period {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{{interval={}, unit={}}}",
            self.interval,
            self.unit_name()
        )
    }
}
