//! Histories that are rolled over: documents go to the index behind an alias, which gives way to a new one when it is full
//! or old, and is in the end deleted (ADR 0461 and 0463).

use std::time::Duration;

use crate::{date_render, units};

/// When that happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rolling {
    /// Whether it is rolled over at all.
    pub enabled: bool,
    /// How many documents an index has, and how old it is, when it is rolled over.
    pub most: u64,
    pub oldest: Duration,
    /// How often that is looked at.
    pub every: Duration,
    /// How long an index is kept.
    pub kept: Duration,
}

/// The settings that say so.
#[derive(Debug)]
pub struct Names {
    /// None when it cannot be turned off.
    pub enabled: Option<&'static str>,
    pub most: &'static str,
    pub oldest: &'static str,
    pub every: &'static str,
    pub kept: &'static str,
}

impl Rolling {
    /// What the settings of `names` say, each with this `value`. What cannot be read is as in `default`.
    #[must_use]
    pub fn of(names: &Names, default: &Self, value: impl Fn(&str) -> String) -> Self {
        let time = |name, default| {
            let read = units::time_value(name, &value(name));
            read.ok().flatten().unwrap_or(default)
        };
        Self {
            enabled: names.enabled.is_none_or(|name| value(name) != "false"),
            // Below zero every index is full.
            most: match value(names.most).parse::<i64>() {
                Ok(most) => u64::try_from(most).unwrap_or(0),
                Err(_) => default.most,
            },
            oldest: time(names.oldest, default.oldest),
            every: time(names.every, default.every),
            kept: time(names.kept, default.kept),
        }
    }
}

/// The name of the index that begins at `now`, below the name `prefix`.
#[must_use]
pub fn index_at(prefix: &str, now: i64) -> String {
    format!("{prefix}{}-1", date_render::render("yyyy.MM.dd", now))
}

#[cfg(test)]
mod tests;
