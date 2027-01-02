//! What a definition is for, and the words of the plugin that differ with it.

use serde_json::Value;

use crate::Refusal;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Purpose {
    /// It looks for anomalies.
    #[default]
    Detect,
    /// It says what comes next.
    Forecast,
}

impl Purpose {
    /// That of a definition as the API shows it.
    #[must_use]
    pub fn of(shown: &Value) -> Self {
        if shown.get(Self::Forecast.interval()).is_some() {
            Self::Forecast
        } else {
            Self::Detect
        }
    }

    /// What OpenSearch calls one.
    #[must_use]
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Detect => "detector",
            Self::Forecast => "forecaster",
        }
    }

    /// The field with the interval.
    #[must_use]
    pub const fn interval(self) -> &'static str {
        match self {
            Self::Detect => "detection_interval",
            Self::Forecast => "forecast_interval",
        }
    }

    pub(super) const fn interval_label(self) -> &'static str {
        match self {
            Self::Detect => "Detection interval",
            Self::Forecast => "Forecasting interval",
        }
    }

    /// What the indices of results that it names have to start with.
    #[must_use]
    pub const fn result_prefix(self) -> &'static str {
        match self {
            Self::Detect => "opensearch-ad-plugin-result-",
            Self::Forecast => "opensearch-forecast-result-",
        }
    }

    /// The alias of the results of all that name no index, and the start of the names of its indices.
    #[must_use]
    pub const fn results(self) -> (&'static str, &'static str) {
        match self {
            Self::Detect => (
                ".opendistro-anomaly-results",
                ".opendistro-anomaly-results-history-",
            ),
            Self::Forecast => (
                "opensearch-forecast-results",
                "opensearch-forecast-results-history-",
            ),
        }
    }

    /// The index that OpenSearch keeps them in, which its answers name, and that of their tasks.
    #[must_use]
    pub const fn indices(self) -> (&'static str, &'static str) {
        match self {
            Self::Detect => (
                ".opendistro-anomaly-detectors",
                ".opendistro-anomaly-detection-state",
            ),
            Self::Forecast => (".opensearch-forecasters", ".opensearch-forecast-state"),
        }
    }

    /// The field of an answer with one.
    #[must_use]
    pub const fn shown_as(self) -> &'static str {
        match self {
            Self::Detect => "anomaly_detector",
            Self::Forecast => "forecaster",
        }
    }

    /// The part of a profile with its last look at old documents.
    #[must_use]
    pub const fn task(self) -> &'static str {
        match self {
            Self::Detect => "ad_task",
            Self::Forecast => "forecast_task",
        }
    }

    /// The refusal of a `name` that another has.
    #[must_use]
    pub fn taken(self, name: &str) -> Refusal {
        let (new, other) = match self {
            Self::Detect => ("anomaly detector", "detector"),
            Self::Forecast => ("forecasters", "forecaster"),
        };
        Refusal {
            status: 409,
            ..Refusal::issue(
                "name",
                format!(
                    "Cannot create {new} with name [{name}] as it's already used by another {other}"
                ),
            )
        }
    }

    /// The refusal of one more than `most`, with categories or without.
    #[must_use]
    pub fn too_many(self, most: usize, is_parted: bool) -> Refusal {
        let kind = if is_parted { "HC" } else { "single-stream" };
        let what = match self {
            Self::Detect => "anomaly detectors",
            Self::Forecast => "forecasters",
        };
        Refusal {
            issue: Some("general_settings"),
            ..Refusal::bad(format!("Can't create more than {most} {kind} {what}."))
        }
    }

    /// The index of what the models know.
    #[must_use]
    pub const fn models(self) -> &'static str {
        match self {
            Self::Detect => ".opendistro-anomaly-checkpoints",
            Self::Forecast => ".opensearch-forecast-checkpoints",
        }
    }

    /// The fewest rows that are looked at together.
    pub(super) const fn least_shingles(self) -> i64 {
        match self {
            Self::Detect => 1,
            Self::Forecast => 4,
        }
    }

    /// The most features, as the settings of OpenSearch have them.
    pub(super) const fn most_features(self) -> usize {
        match self {
            Self::Detect => 5,
            Self::Forecast => 1,
        }
    }

    /// The refusal of a `part` that does not fit: OpenSearch gives it the status 500 for a forecaster.
    #[must_use]
    pub fn unfit(self, part: &'static str, reason: impl Into<String>) -> Refusal {
        let status = match self {
            Self::Detect => 400,
            Self::Forecast => 500,
        };
        Refusal {
            status,
            ..Refusal::issue(part, reason)
        }
    }
}

#[cfg(test)]
mod tests;
