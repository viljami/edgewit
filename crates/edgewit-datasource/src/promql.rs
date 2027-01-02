//! Queries in the language of Prometheus, as OpenSearch writes what PPL asks of a metric.

use std::fmt::{self, Display, Formatter};

/// How many steps a query without a `span` has at most.
const STEPS: i64 = 250;

/// The seconds that are read where a query names one end of its time, or none.
const HOUR: i64 = 60 * 60;

/// What is read of a metric.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selected {
    pub metric: String,
    /// The labels that a series must have, by their names, `None` without any condition.
    pub labels: Option<Vec<(String, String)>>,
}

impl Display for Selected {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(&self.metric)?;
        let Some(labels) = &self.labels else {
            return Ok(());
        };
        let labels = labels
            .iter()
            .map(|(name, value)| [name.as_str(), &quoted(value)].join("="));
        write!(f, "{{{}}}", labels.collect::<Vec<_>>().join(" , "))
    }
}

/// `text` between quotation marks. Those of JSON escape nothing that Prometheus does not know.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// The functions that Prometheus has over time and over series.
pub const FUNCTIONS: [&str; 5] = ["count", "min", "max", "avg", "sum"];

/// A query of a range of time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    pub query: String,
    /// In seconds.
    pub start: i64,
    pub end: i64,
    /// As Prometheus reads it: `15s`.
    pub step: String,
}

impl Range {
    /// The values of `selected` between `start` and `end`, where a query names them, and else in the hour beside the other
    /// or before `now`.
    #[must_use]
    pub fn of(selected: &Selected, ends: (Option<i64>, Option<i64>), now: i64) -> Self {
        let (start, end) = match ends {
            (Some(start), Some(end)) => (start, end),
            (Some(start), None) => (start, start.saturating_add(HOUR)),
            (None, end) => {
                let end = end.unwrap_or(now);
                (end.saturating_sub(HOUR), end)
            }
        };
        let step = (end.saturating_sub(start) / STEPS).max(1);
        Self {
            query: selected.to_string(),
            start,
            end,
            step: format!("{step}s"),
        }
    }

    /// The values that `function`, one of [`FUNCTIONS`], makes of those of each `step`, and of the series with the same
    /// labels `by`.
    #[must_use]
    pub fn grouped(mut self, function: &str, by: &[String], step: String) -> Self {
        let by = by.join(", ");
        let by = if by.is_empty() {
            by
        } else {
            format!("by({by})")
        };
        self.query = format!(
            "{function} {by} ({function}_over_time({}[{step}]))",
            self.query
        );
        self.step = step;
        self
    }

    /// The parameters that ask for it.
    #[must_use]
    pub fn pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("query", self.query.clone()),
            ("start", self.start.to_string()),
            ("end", self.end.to_string()),
            ("step", self.step.clone()),
        ]
    }
}

impl Display for Range {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let Self {
            query,
            start,
            end,
            step,
        } = self;
        write!(
            f,
            "PrometheusQueryRequest(promQl={query}, startTime={start}, endTime={end}, step={step})"
        )
    }
}

#[cfg(test)]
mod tests;
