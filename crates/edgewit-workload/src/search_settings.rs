//! `settings` of a group: what holds for its searches that say nothing of their own.

use std::{collections::BTreeMap, time::Duration};

use edgewit_core::{error::IndexError, setting, units};

/// The settings, by their dotted names, with their values as text.
pub type Settings = BTreeMap<String, String>;

/// How long a search looks for documents.
pub const TIMEOUT: &str = "search.default_search_timeout";
/// How long a search may take before it fails.
pub const CANCEL_AFTER: &str = "search.cancel_after_time_interval";
/// The most buckets that a search may show.
pub const MAX_BUCKETS: &str = "search.max_buckets";
/// Whether the settings also hold for a search that says something else.
pub const OVERRIDE: &str = "override_request_values";
/// Two that Edgewit has no use for: how many shards are asked at once, and how many answers are joined at once.
const CONCURRENT: &str = "search.max_concurrent_shard_requests";
const REDUCED: &str = "search.batched_reduce_size";

/// Refuses a setting that groups do not have, and a value that it does not take.
///
/// # Errors
///
/// OpenSearch's 400.
pub fn check(name: &str, text: Option<&str>) -> Result<(), IndexError> {
    if ![
        TIMEOUT,
        CANCEL_AFTER,
        CONCURRENT,
        REDUCED,
        MAX_BUCKETS,
        OVERRIDE,
    ]
    .contains(&name)
    {
        let reason = format!("Unknown WLM setting: {name}");
        return Err(IndexError::illegal_argument(reason));
    }
    let Some(text) = text else {
        return Ok(());
    };
    let whole = |min| setting::whole(name, text, min, i32::MAX).map(|_| ());
    match name {
        CONCURRENT => whole(1),
        REDUCED => whole(2),
        MAX_BUCKETS => whole(0),
        OVERRIDE => setting::boolean(text).map(|_| ()),
        _ => units::time_value(name, text).map(|_| ()),
    }
    .map_err(|refused| {
        let reason = format!("Invalid value '{text}' for {name}: {}", refused.reason);
        IndexError::illegal_argument(reason)
    })
}

/// The time that the setting `name` sets, with its text; none for `-1`.
#[must_use]
pub fn time<'a>(settings: &'a Settings, name: &str) -> Option<(&'a str, Duration)> {
    let text = settings.get(name)?;
    Some((text, units::time_value(name, text).ok()??))
}

#[must_use]
pub fn max_buckets(settings: &Settings) -> Option<usize> {
    settings.get(MAX_BUCKETS)?.parse().ok()
}

/// Whether a search's own values give way to these.
#[must_use]
pub fn overrides(settings: &Settings) -> bool {
    settings.get(OVERRIDE).is_some_and(|text| text == "true")
}

#[cfg(test)]
mod tests;
