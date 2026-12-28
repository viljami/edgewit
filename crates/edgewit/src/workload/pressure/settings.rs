//! The cluster settings of search backpressure.

use std::time::Duration;

use edgewit_core::java_number;
use edgewit_workload::pressure::Limits;

use crate::{cluster_settings::Store, error::OpenSearchError};

/// Whether searches are stopped, only named in the log, or neither.
pub const MODE: &str = "search_backpressure.mode";
/// From which share of its processors and of its memory the node is short of them, and after how many looks in a row.
pub const CPU: &str = "search_backpressure.node_duress.cpu_threshold";
pub const MEMORY: &str = "search_backpressure.node_duress.heap_threshold";
pub const BREACHES: &str = "search_backpressure.node_duress.num_successive_breaches";

/// The settings of one kind of task.
#[derive(Debug)]
pub struct Names {
    /// How many are stopped at most: for each one that is done, in each millisecond, and at once.
    pub ratio: &'static str,
    pub rate: &'static str,
    pub burst: &'static str,
    /// The share of the memory that all of them must use before one is stopped.
    pub all: &'static str,
    /// What one may use.
    pub cpu: &'static str,
    pub elapsed: &'static str,
    pub memory: &'static str,
    pub variance: &'static str,
    /// Over how many of the last ones the memory is averaged.
    pub window: &'static str,
}

/// Whole searches, on the node that was asked.
pub const WHOLE: Names = Names {
    ratio: "search_backpressure.search_task.cancellation_ratio",
    rate: "search_backpressure.search_task.cancellation_rate",
    burst: "search_backpressure.search_task.cancellation_burst",
    all: "search_backpressure.search_task.total_heap_percent_threshold",
    cpu: "search_backpressure.search_task.cpu_time_millis_threshold",
    elapsed: "search_backpressure.search_task.elapsed_time_millis_threshold",
    memory: "search_backpressure.search_task.heap_percent_threshold",
    variance: "search_backpressure.search_task.heap_variance",
    window: "search_backpressure.search_task.heap_moving_average_window_size",
};

/// The parts of searches that a node does.
pub const PART: Names = Names {
    ratio: "search_backpressure.search_shard_task.cancellation_ratio",
    rate: "search_backpressure.search_shard_task.cancellation_rate",
    burst: "search_backpressure.search_shard_task.cancellation_burst",
    all: "search_backpressure.search_shard_task.total_heap_percent_threshold",
    cpu: "search_backpressure.search_shard_task.cpu_time_millis_threshold",
    elapsed: "search_backpressure.search_shard_task.elapsed_time_millis_threshold",
    memory: "search_backpressure.search_shard_task.heap_percent_threshold",
    variance: "search_backpressure.search_shard_task.heap_variance",
    window: "search_backpressure.search_shard_task.heap_moving_average_window_size",
};

/// The older names of [`PART`]'s ratio, rate and burst, which hold where those are not set.
pub const OLD_RATIO: &str = "search_backpressure.cancellation_ratio";
pub const OLD_RATE: &str = "search_backpressure.cancellation_rate";
pub const OLD_BURST: &str = "search_backpressure.cancellation_burst";

/// OpenSearch's name of the modes, for its error.
pub(crate) const MODES: &str = "SearchBackpressureMode";

/// `search_backpressure.mode`, and those of admission control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Enforced,
    MonitorOnly,
    Disabled,
}

impl Mode {
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "enforced" => Some(Self::Enforced),
            "monitor_only" => Some(Self::MonitorOnly),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }

    pub(crate) fn of(settings: &Store) -> Self {
        Self::named(&settings.value(MODE)).unwrap_or(Self::MonitorOnly)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Enforced => "enforced",
            Self::MonitorOnly => "monitor_only",
            Self::Disabled => "disabled",
        }
    }
}

/// Refuses a mode that there is not, `modes` being OpenSearch's name of them.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_mode(modes: &str, text: &str) -> Result<(), OpenSearchError> {
    let refused = || OpenSearchError::illegal_argument(format!("Invalid {modes}: {text}"));
    Mode::named(text).map(|_| ()).ok_or_else(refused)
}

/// Refuses a `number` of the setting `name` that is not above zero, or above `most`.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_above_zero(name: &str, number: f64, most: f64) -> Result<(), OpenSearchError> {
    let refused = |reason| Err(OpenSearchError::illegal_argument(reason));
    if number <= 0.0 {
        refused(format!("{name} must be > 0"))
    } else if number > most {
        refused(format!("{name} must be <= {most:?}"))
    } else {
        Ok(())
    }
}

/// The value of a setting that is a number.
pub(super) fn number(settings: &Store, name: &str) -> f64 {
    java_number::parse_double(&settings.value(name)).unwrap_or_default()
}

/// The number of `name`, or of its `older` name where it is not set.
fn number_or(settings: &Store, name: &str, older: Option<&str>) -> f64 {
    let is_set = settings.get(name).is_some();
    number(settings, older.filter(|_| !is_set).unwrap_or(name))
}

impl Names {
    /// How many tasks may be stopped: for each one that is done, in each millisecond, and at once.
    pub(super) fn pace(&self, settings: &Store) -> (f64, f64, f64) {
        let older = |name| (self.ratio == PART.ratio).then_some(name);
        (
            number_or(settings, self.ratio, older(OLD_RATIO)),
            number_or(settings, self.rate, older(OLD_RATE)),
            number_or(settings, self.burst, older(OLD_BURST)),
        )
    }

    /// What one task may use on a node with `memory` bytes.
    pub(super) fn limits(&self, settings: &Store, memory: f64) -> Limits {
        let time = |name| Duration::from_millis(settings.value(name).parse().unwrap_or(u64::MAX));
        Limits {
            cpu: time(self.cpu),
            elapsed: time(self.elapsed),
            bytes: number(settings, self.memory) * memory,
            variance: number(settings, self.variance),
        }
    }

    /// Over how many of the last tasks the memory is averaged.
    pub(super) fn window(&self, settings: &Store) -> usize {
        settings.value(self.window).parse().unwrap_or(1)
    }
}

#[cfg(test)]
mod tests;
