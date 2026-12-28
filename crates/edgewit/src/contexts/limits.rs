//! How long scrolls and points in time may live, and how many may be open, as the cluster settings say (ADR 0444).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use std::{
    sync::{PoisonError, RwLock},
    time::Duration,
};

use edgewit_core::{
    error::{ErrorKind, IndexError},
    units,
};

use crate::error::OpenSearchError;

/// How long a context lives that does not say it. Edgewit has none such: the setting bounds the two after it, as in
/// OpenSearch.
pub const DEFAULT_KEEP_ALIVE: &str = "search.default_keep_alive";
/// How long a scroll may live after a request.
pub const SCROLL_KEEP_ALIVE: &str = "search.max_keep_alive";
/// How long a point in time may live after a request.
pub const PIT_KEEP_ALIVE: &str = "point_in_time.max_keep_alive";
/// How many scrolls a node keeps open.
pub const SCROLLS: &str = "search.max_open_scroll_context";
/// How many points in time a node keeps open.
pub const PITS: &str = "search.max_open_pit_context";

/// A scroll or a point in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Scroll,
    Pit,
}

/// What the settings say of one [`Kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Limit {
    open: usize,
    keep_alive: Duration,
}

/// What the settings say of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    scroll: Limit,
    pit: Limit,
}

const DAY: Duration = Duration::from_secs(86_400);

/// OpenSearch's defaults.
pub const DEFAULT: Limits = Limits {
    scroll: Limit {
        open: 500,
        keep_alive: DAY,
    },
    pit: Limit {
        open: 300,
        keep_alive: DAY,
    },
};

/// Those of this node, as `PUT _cluster/settings` last set them.
static NODE: RwLock<Limits> = RwLock::new(DEFAULT);

/// Sets this node's from the values of the settings, each read with `value`.
pub fn set(value: impl Fn(&str) -> String) {
    *NODE.write().unwrap_or_else(PoisonError::into_inner) = Limits::of(value);
}

/// This node's.
#[must_use]
pub fn get() -> Limits {
    *NODE.read().unwrap_or_else(PoisonError::into_inner)
}

impl Limits {
    fn of(value: impl Fn(&str) -> String) -> Self {
        let limit = |open: &str, keep_alive: &str, default: Limit| Limit {
            open: value(open).parse().unwrap_or(default.open),
            keep_alive: crate::params::duration(&value(keep_alive)).unwrap_or(default.keep_alive),
        };
        Self {
            scroll: limit(SCROLLS, SCROLL_KEEP_ALIVE, DEFAULT.scroll),
            pit: limit(PITS, PIT_KEEP_ALIVE, DEFAULT.pit),
        }
    }

    fn of_kind(self, kind: Kind) -> Limit {
        match kind {
            Kind::Scroll => self.scroll,
            Kind::Pit => self.pit,
        }
    }

    /// Refuses one more context when `open` are.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429.
    pub fn check_open(self, kind: Kind, open: usize) -> Result<(), IndexError> {
        let most = self.of_kind(kind).open;
        if open < most {
            return Ok(());
        }
        let (what, setting) = match kind {
            Kind::Scroll => ("scroll", SCROLLS),
            Kind::Pit => ("Point In Time", PITS),
        };
        Err(IndexError::of(
            ErrorKind::RejectedExecutionException,
            format!(
                "Trying to create too many {what} contexts. Must be less than or equal to: [{most}]. This limit can be \
                 set by changing the [{setting}] setting."
            ),
        ))
    }

    /// Refuses a context that would live longer than it may.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check_keep_alive(self, kind: Kind, asked: Duration) -> Result<(), IndexError> {
        let most = self.of_kind(kind).keep_alive;
        if asked <= most {
            return Ok(());
        }
        let setting = match kind {
            Kind::Scroll => SCROLL_KEEP_ALIVE,
            Kind::Pit => PIT_KEEP_ALIVE,
        };
        Err(IndexError::illegal_argument(format!(
            "Keep alive for request ({}) is too large. It must be less than ({}). This limit can be set by changing \
             the [{setting}] cluster level setting.",
            shown(asked),
            shown(most)
        )))
    }
}

/// Refuses settings, each read with `value`, whose default keep-alive is longer than the longest.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_order(value: impl Fn(&str) -> String) -> Result<(), OpenSearchError> {
    let read = |name| crate::params::duration(&value(name)).unwrap_or_default();
    let default = read(DEFAULT_KEEP_ALIVE);
    for (setting, what) in [(SCROLL_KEEP_ALIVE, ""), (PIT_KEEP_ALIVE, " for PIT")] {
        let most = read(setting);
        if default > most {
            return Err(OpenSearchError::illegal_argument(format!(
                "Default keep alive setting for request [{DEFAULT_KEEP_ALIVE}] should be smaller than max keep \
                 alive{what} [{setting}], was ({} > {})",
                shown(default),
                shown(most)
            )));
        }
    }
    Ok(())
}

/// `time` as OpenSearch writes it.
pub(crate) fn shown(time: Duration) -> String {
    if time.is_zero() {
        return "0s".to_owned();
    }
    units::time_text(i64::try_from(time.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;
