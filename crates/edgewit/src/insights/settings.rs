//! The cluster settings of the top searches.

use std::time::Duration;

use edgewit_core::units;

use super::record::Metric;
use crate::{cluster_settings::Store, error::OpenSearchError};

/// For each metric: whether its top searches are kept, how many of them, and for how long a window lasts.
pub const LATENCY: [&str; 3] = [
    "search.insights.top_queries.latency.enabled",
    "search.insights.top_queries.latency.top_n_size",
    "search.insights.top_queries.latency.window_size",
];
pub const CPU: [&str; 3] = [
    "search.insights.top_queries.cpu.enabled",
    "search.insights.top_queries.cpu.top_n_size",
    "search.insights.top_queries.cpu.window_size",
];
pub const MEMORY: [&str; 3] = [
    "search.insights.top_queries.memory.enabled",
    "search.insights.top_queries.memory.top_n_size",
    "search.insights.top_queries.memory.window_size",
];
/// The most characters that are kept of a search.
pub const LONGEST_SOURCE: &str = "search.insights.top_queries.max_source_length";

const MINUTE: u64 = 60_000;

/// The windows shorter than an hour, in minutes.
const SHORT: [u64; 4] = [1, 5, 10, 30];

/// Refuses a window that is neither one of the short ones nor whole hours up to a day.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_window(name: &str, text: &str) -> Result<(), OpenSearchError> {
    let refused = |reason: String| Err(OpenSearchError::illegal_argument(reason));
    let window = units::time_value(name, text)?.unwrap_or_default();
    if window < Duration::from_millis(MINUTE) {
        return refused(format!(
            "failed to parse value [{text}] for setting [{name}], must be >= [1m]"
        ));
    }
    let shown = units::nanos_text(u64::try_from(window.as_nanos()).unwrap_or(u64::MAX));
    if window > Duration::from_millis(24 * 60 * MINUTE) {
        return refused(format!(
            "Window size setting should be between [1m, 1d], was ({shown})"
        ));
    }
    let is_short = SHORT
        .iter()
        .any(|minutes| window == Duration::from_millis(minutes * MINUTE));
    if is_short || (window.as_secs() / 60).is_multiple_of(60) {
        return Ok(());
    }
    refused(format!(
        "Window size should be a multiple of 1 hour, or one of [1m, 5m, 10m, 30m], was ({shown})"
    ))
}

/// The settings of one metric.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Limits {
    pub enabled: bool,
    pub size: usize,
    /// Milliseconds, whole minutes.
    pub window: u64,
}

impl Limits {
    pub(super) fn of(settings: &Store, metric: Metric) -> Self {
        let [enabled, size, window] = match metric {
            Metric::Latency => LATENCY,
            Metric::Cpu => CPU,
            Metric::Memory => MEMORY,
        };
        let window = units::given_ms(&settings.value(window)).unwrap_or_default();
        Self {
            enabled: settings.is_on(enabled),
            size: settings.value(size).parse().unwrap_or_default(),
            window: (window / MINUTE).max(1) * MINUTE,
        }
    }
}

pub(super) fn longest_source(settings: &Store) -> usize {
    settings.value(LONGEST_SOURCE).parse().unwrap_or_default()
}

#[cfg(test)]
mod tests;
