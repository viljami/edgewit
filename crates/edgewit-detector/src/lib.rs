//! Anomaly detectors as OpenSearch's anomaly detection plugin has them (ADR 0346): what a detector is ([`definition`]
//! with its [`feature`]s, [`rule`]s and [`period`]s), what it searches ([`search`]), the rows that the answers become
//! ([`row`]), what learns them ([`model`]), the documents of its results ([`result`]), its tasks ([`task`]) and which of
//! its entities had the most anomalies ([`top`]). The plugin's forecasters (ADR 0511) share most of that, and have what
//! learns their rows and its documents in [`forecast`], and the entities with the highest forecasts in
//! [`top_forecasts`]. The crate does not search or keep anything, and it is told the time.
//! <https://docs.opensearch.org/3.10/observing-your-data/ad/index/>

pub mod advise;
pub mod definition;
pub mod entity;
pub mod feature;
mod fields;
pub mod fill;
pub mod forecast;
pub mod learner;
pub mod model;
pub mod period;
pub mod result;
pub mod row;
pub mod rule;
pub mod search;
pub mod task;
pub mod top;
pub mod top_forecasts;

/// A request that is refused: its status, the type of the error, and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub reason: String,
    /// The part of the detector that is wrong, as `_validate` names it.
    pub issue: Option<&'static str>,
}

impl Refusal {
    /// A 400 for a request that cannot be read.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self {
            status: 400,
            kind: "illegal_argument_exception",
            reason: reason.into(),
            issue: None,
        }
    }

    /// One of the plugin's own, with `status`.
    #[must_use]
    pub fn status(status: u16, reason: impl Into<String>) -> Self {
        Self {
            status,
            kind: "status_exception",
            reason: reason.into(),
            issue: None,
        }
    }

    /// A 400 for a detector whose `part` is wrong.
    #[must_use]
    pub fn issue(part: &'static str, reason: impl Into<String>) -> Self {
        Self {
            issue: Some(part),
            ..Self::status(400, reason)
        }
    }
}
