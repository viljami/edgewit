//! `monitor.fs.health.refresh_interval` (ADR 0478), named as in OpenSearch: how often a node checks its disk.

use std::time::Duration;

use serde::Deserialize;

pub const SETTING: &str = "monitor.fs.health.refresh_interval";

/// `monitor.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Monitor {
    pub fs: Fs,
}

/// `monitor.fs.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fs {
    pub health: Health,
}

/// `monitor.fs.health.*`.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Health {
    /// A time value.
    pub refresh_interval: String,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            refresh_interval: "60s".to_owned(),
        }
    }
}

impl Health {
    /// The time between two checks, once [`Self::check`] found no fault.
    #[must_use]
    pub fn interval(&self) -> Duration {
        crate::params::duration(&self.refresh_interval).unwrap_or(Duration::from_secs(60))
    }

    /// The key and reason when a value is refused.
    pub(super) fn check(&self) -> Option<(&'static str, String)> {
        let interval = crate::params::duration(&self.refresh_interval);
        interval.is_none_or(|time| time.is_zero()).then(|| {
            (
                SETTING,
                "must be a time of at least 1ms, such as 60s".to_owned(),
            )
        })
    }
}

#[cfg(test)]
mod tests;
