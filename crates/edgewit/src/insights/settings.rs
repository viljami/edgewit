//! The cluster settings of the top searches.

use std::time::Duration;

use edgewit_core::units;
use serde_json::Value;

use super::record::Metric;
use crate::{cluster_settings::Store, error::OpenSearchError, ml::settings::listed};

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

/// Whether similar searches count together: `none` or `similarity`.
pub const GROUP_BY: &str = "search.insights.top_queries.grouping.group_by";
/// How many groups are counted besides the top ones.
pub const MOST_GROUPS: &str = "search.insights.top_queries.grouping.max_groups_excluding_topn";
/// Whether searches of other fields, or of fields of another type, are no similar ones.
pub const BY_NAME: &str = "search.insights.top_queries.grouping.attributes.field_name";
pub const BY_TYPE: &str = "search.insights.top_queries.grouping.attributes.field_type";
/// The indices whose searches do not count, with `*` for any letters.
pub const EXCLUDED: &str = "search.insights.top_queries.excluded_indices";
/// Whose searches a user sees: `none` for all, `username` or `backend_roles`.
pub const FILTER: &str = "search.insights.top_queries.filter_by_mode";
/// Where the top searches of a window go once it has ended: `none`, `debug` for the log or `local_index`.
pub const SINK: &str = "search.insights.top_queries.exporter.type";
/// After how many days their indices are deleted.
pub const DAYS: &str = "search.insights.top_queries.exporter.delete_after_days";
/// What OpenSearch 3.10 would recommend, had it any rule that recommends something.
pub const RECOMMENDATIONS: [&str; 4] = [
    "search.insights.recommendations.enabled",
    "search.insights.recommendations.min_confidence",
    "search.insights.recommendations.max_count",
    "search.insights.recommendations.enabled_rules",
];

/// How long the searches that end are kept after somebody asked for them last.
pub const IDLE: &str = "search.insights.live_queries.cache.idle_timeout";

const MINUTE: u64 = 60_000;

/// The windows shorter than an hour, in minutes.
const SHORT: [u64; 4] = [1, 5, 10, 30];

/// The settings that take one of a few words, in any case.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Choice {
    Group,
    Filter,
    Sink,
}

/// Refuses `text` unless it is a word of the setting.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_choice(choice: Choice, text: &str) -> Result<(), OpenSearchError> {
    let (words, reason): (&[&str], _) = match choice {
        Choice::Group => (
            &["none", "similarity"],
            format!("Invalid grouping type [{text}], type should be one of [NONE, SIMILARITY]"),
        ),
        Choice::Filter => (
            &["none", "username", "backend_roles"],
            format!(
                "Invalid filter_by_mode value: [{text}]. Valid values are: none, username, backend_roles"
            ),
        ),
        Choice::Sink => (
            &["none", "debug", "local_index"],
            format!(
                "Invalid exporter type [{text}], type should be one of [none, debug, local_index]"
            ),
        ),
    };
    if words.contains(&text.to_lowercase().as_str()) {
        return Ok(());
    }
    Err(OpenSearchError::illegal_argument(reason))
}

/// The names of indices in `value`: a list, or a text with commas between them.
///
/// # Errors
///
/// OpenSearch's 400 for a name that no index can have.
pub(crate) fn read_excluded(value: &Value) -> Result<Vec<String>, OpenSearchError> {
    let refused = |reason: &str| Err(OpenSearchError::illegal_argument(reason.to_owned()));
    let names = match value {
        // Commas at the end count for nothing.
        Value::String(text) => match text.trim_end_matches(',') {
            "" => Vec::new(),
            text => text.split(',').map(|name| name.trim().to_owned()).collect(),
        },
        list => listed(list),
    };
    for name in &names {
        if name.trim().is_empty() {
            return refused("Excluded index name cannot be blank.");
        }
        if name.chars().any(char::is_uppercase) {
            return refused("Index name must be lowercase.");
        }
    }
    Ok(names)
}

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

/// Refuses a time for [`IDLE`] that is neither none nor 2 to 10 minutes.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_idle(name: &str, text: &str) -> Result<(), OpenSearchError> {
    let refused = |reason: String| Err(OpenSearchError::illegal_argument(reason));
    let Some(idle) = units::time_value(name, text)? else {
        return refused(format!(
            "failed to parse value [{text}] for setting [{name}], must be >= [0ms]"
        ));
    };
    let is_known = |idle| (2 * MINUTE..=10 * MINUTE).contains(&idle);
    if idle.is_zero() || is_known(u64::try_from(idle.as_millis()).unwrap_or(u64::MAX)) {
        return Ok(());
    }
    refused(
        "Live queries cache idle timeout must be 0 (disabled) or between 2 and 10 minutes"
            .to_owned(),
    )
}

/// The milliseconds of [`IDLE`].
pub(super) fn idle(settings: &Store) -> u64 {
    units::given_ms(&settings.value(IDLE)).unwrap_or_default()
}

/// The settings of one metric.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Limits {
    pub enabled: bool,
    pub size: usize,
    /// Milliseconds, whole minutes.
    pub window: u64,
    /// How many groups of similar searches are counted besides the top ones; `None` if each search counts alone.
    pub groups: Option<usize>,
}

/// The names of the settings of `metric`.
pub(super) const fn names(metric: Metric) -> [&'static str; 3] {
    match metric {
        Metric::Latency => LATENCY,
        Metric::Cpu => CPU,
        Metric::Memory => MEMORY,
    }
}

impl Limits {
    pub(super) fn of(settings: &Store, metric: Metric) -> Self {
        let [enabled, size, window] = names(metric);
        let window = units::given_ms(&settings.value(window)).unwrap_or_default();
        Self {
            enabled: settings.is_on(enabled),
            size: settings.value(size).parse().unwrap_or_default(),
            window: (window / MINUTE).max(1) * MINUTE,
            groups: is_grouping(settings)
                .then(|| settings.value(MOST_GROUPS).parse().unwrap_or_default()),
        }
    }
}

/// Whether similar searches count together.
pub(super) fn is_grouping(settings: &Store) -> bool {
    settings.value(GROUP_BY).eq_ignore_ascii_case("similarity")
}

/// Where the top searches of a window go once it has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sink {
    Nowhere,
    Log,
    Index,
}

pub(super) fn sink(settings: &Store) -> Sink {
    match settings.value(SINK).to_lowercase().as_str() {
        "local_index" => Sink::Index,
        "debug" => Sink::Log,
        _ => Sink::Nowhere,
    }
}

/// The days of [`DAYS`].
pub(super) fn days(settings: &Store) -> i64 {
    settings.value(DAYS).parse().unwrap_or_default()
}

/// The indices whose searches do not count.
pub(super) fn excluded(settings: &Store) -> Vec<String> {
    let names = settings.get(EXCLUDED);
    let names = names.and_then(|names| serde_json::from_str(&names).ok());
    names.unwrap_or_default()
}

pub(super) fn longest_source(settings: &Store) -> usize {
    settings.value(LONGEST_SOURCE).parse().unwrap_or_default()
}

#[cfg(test)]
mod tests;
