//! The settings of the slow logs (ADR 0286): from how long on a search or a write is logged, and what is said of it.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/logs/#slow-logs>

use std::time::Duration;

use tracing::Level;

use super::{IndexSettings, boolean};
use crate::{error::IndexError, units};

/// The settings and OpenSearch's defaults: nothing is logged.
pub(super) const DEFAULTS: [(&str, &str); 16] = [
    ("index.indexing.slowlog.level", "TRACE"),
    ("index.indexing.slowlog.reformat", "true"),
    ("index.indexing.slowlog.source", "1000"),
    ("index.indexing.slowlog.threshold.index.debug", "-1"),
    ("index.indexing.slowlog.threshold.index.info", "-1"),
    ("index.indexing.slowlog.threshold.index.trace", "-1"),
    ("index.indexing.slowlog.threshold.index.warn", "-1"),
    ("index.search.slowlog.level", "TRACE"),
    ("index.search.slowlog.threshold.fetch.debug", "-1"),
    ("index.search.slowlog.threshold.fetch.info", "-1"),
    ("index.search.slowlog.threshold.fetch.trace", "-1"),
    ("index.search.slowlog.threshold.fetch.warn", "-1"),
    ("index.search.slowlog.threshold.query.debug", "-1"),
    ("index.search.slowlog.threshold.query.info", "-1"),
    ("index.search.slowlog.threshold.query.trace", "-1"),
    ("index.search.slowlog.threshold.query.warn", "-1"),
];

/// The levels, the most important first.
const LEVELS: [(&str, Level); 4] = [
    ("warn", Level::WARN),
    ("info", Level::INFO),
    ("debug", Level::DEBUG),
    ("trace", Level::TRACE),
];

/// What a slow log measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Finding the hits on a shard.
    Query,
    /// Reading the hits to show.
    Fetch,
    /// Writing a document.
    Index,
    /// A whole search, on all its shards.
    Request,
}

impl Phase {
    /// Its setting for the lowest level, and the start of those of its thresholds.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Query => (
                "index.search.slowlog.level",
                "index.search.slowlog.threshold.query.",
            ),
            Self::Fetch => (
                "index.search.slowlog.level",
                "index.search.slowlog.threshold.fetch.",
            ),
            Self::Index => (
                "index.indexing.slowlog.level",
                "index.indexing.slowlog.threshold.index.",
            ),
            Self::Request => (
                "cluster.search.request.slowlog.level",
                "cluster.search.request.slowlog.threshold.",
            ),
        }
    }
}

/// From how long on something is logged, and at which level, the most important first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thresholds(Vec<(Duration, Level)>);

impl Thresholds {
    /// Those of `phase`, each setting read with `given`; `None` when it is never logged.
    #[must_use]
    pub fn of<T: AsRef<str>>(phase: Phase, given: impl Fn(&str) -> Option<T>) -> Option<Self> {
        let (lowest, prefix) = phase.names();
        let lowest = given(lowest).and_then(|name| level(name.as_ref()));
        let thresholds: Vec<_> = LEVELS
            .iter()
            .filter(|(_, level)| lowest.is_none_or(|lowest| *level <= lowest))
            .filter_map(|(level_name, level)| {
                let key = format!("{prefix}{level_name}");
                let threshold = units::time_value(&key, given(&key)?.as_ref()).ok()??;
                Some((threshold, *level))
            })
            .collect();
        (!thresholds.is_empty()).then_some(Self(thresholds))
    }

    /// The level at which what took `took` is logged, if it is.
    #[must_use]
    pub fn level(&self, took: Duration) -> Option<Level> {
        let passed = self.0.iter().find(|(threshold, _)| took > *threshold);
        passed.map(|(_, level)| *level)
    }
}

/// How the source of a slow write is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceShown {
    /// Without the spaces it was given with.
    pub reformatted: bool,
    /// The most UTF-16 units of it.
    pub length: usize,
}

impl IndexSettings {
    /// When `phase` is logged; `None` when it never is, as by default.
    #[must_use]
    pub fn slow_log(&self, phase: Phase) -> Option<Thresholds> {
        Thresholds::of(phase, |key| self.without_effect.get(key))
    }

    /// How the indexing slow log shows a source.
    #[must_use]
    pub fn slow_log_source(&self) -> SourceShown {
        let given = |name: &str| {
            let key = format!("index.indexing.slowlog.{name}");
            self.without_effect.get(&key).map(String::as_str)
        };
        SourceShown {
            reformatted: given("reformat") != Some("false"),
            length: given("source").map_or(1000, |text| length(text).unwrap_or(0)),
        }
    }
}

fn level(name: &str) -> Option<Level> {
    let level = LEVELS
        .iter()
        .find(|(level, _)| level.eq_ignore_ascii_case(name))?;
    Some(level.1)
}

/// The most of a source that `text` allows: a number, all for `true` and nothing for `false`, `-5` or no text.
fn length(text: &str) -> Result<usize, IndexError> {
    match text.parse::<i32>() {
        Ok(length) => Ok(usize::try_from(length).unwrap_or(0)),
        Err(_) if text.is_empty() => Ok(0),
        Err(_) => Ok(if boolean(text)? { usize::MAX } else { 0 }),
    }
}

/// Refuses a `name` that is no level.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_level(name: &str) -> Result<(), IndexError> {
    if level(name).is_some() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "No enum constant org.opensearch.common.logging.SlowLogLevel.{}",
        name.to_uppercase()
    )))
}

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    DEFAULTS.iter().any(|(name, _)| *name == key)
}

/// Checks `value` as OpenSearch does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check(key: &str, value: &str) -> Result<(), IndexError> {
    match key.rsplit('.').next() {
        Some("level") => check_level(value),
        Some("reformat") => boolean(value).map(drop),
        Some("source") => length(value).map(drop),
        _ => units::time_value(key, value).map(drop),
    }
}

#[cfg(test)]
mod tests;
