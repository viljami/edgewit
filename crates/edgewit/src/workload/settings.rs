//! The cluster settings of workload management.

use edgewit_core::java_number;
use edgewit_workload::limits::Resource;

use crate::{cluster_settings::Store, error::OpenSearchError};

/// Whether groups are limited, only counted, or neither.
pub const MODE: &str = "wlm.workload_group.mode";
/// How often the use of the groups is looked at, in milliseconds.
pub const INTERVAL: &str = "wlm.workload_group.enforcement_interval";
/// How many of these looks in a row must find the node with too much to do until it counts.
pub const STREAK: &str = "wlm.workload_group.duress_streak";
/// How many groups there may be.
pub const MOST: &str = "node.workload_group.max_count";
/// How many rules there may be.
pub const MOST_RULES: &str = "wlm.autotagging.max_rules";
/// Which part of a group's limit it may use before searches are refused, and before they are stopped.
pub const CPU_REJECTION: &str = "wlm.workload_group.node.cpu_rejection_threshold";
pub const CPU_CANCELLATION: &str = "wlm.workload_group.node.cpu_cancellation_threshold";
pub const MEMORY_REJECTION: &str = "wlm.workload_group.node.memory_rejection_threshold";
pub const MEMORY_CANCELLATION: &str = "wlm.workload_group.node.memory_cancellation_threshold";

/// `wlm.workload_group.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Enabled,
    MonitorOnly,
    Disabled,
}

impl Mode {
    fn named(name: &str) -> Option<Self> {
        match name {
            "enabled" => Some(Self::Enabled),
            "monitor_only" => Some(Self::MonitorOnly),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }

    pub(crate) fn of(settings: &Store) -> Self {
        Self::named(&settings.value(MODE)).unwrap_or(Self::MonitorOnly)
    }
}

/// Refuses a mode that there is not.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_mode(text: &str) -> Result<(), OpenSearchError> {
    let refused = || OpenSearchError::illegal_argument(format!("{text} is an invalid WlmMode"));
    Mode::named(text).map(|_| ()).ok_or_else(refused)
}

/// Refuses a threshold under zero or over `most`, which would leave too little of the node.
///
/// # Errors
///
/// OpenSearch's 400 for the setting `name`.
pub(crate) fn check_threshold(name: &str, number: f64, most: f64) -> Result<(), OpenSearchError> {
    let refused = |reason| Err(OpenSearchError::illegal_argument(reason));
    if number > most {
        refused(format!(
            "{name} value cannot be greater than {most} as it can result in a node drop"
        ))
    } else if number < 0.0 {
        refused(format!("{name} value cannot be negative"))
    } else {
        Ok(())
    }
}

/// Refuses to stop searches sooner than new ones are refused. `text` gives the value of a setting.
///
/// # Errors
///
/// OpenSearch's 400.
pub(crate) fn check_order(text: impl Fn(&str) -> String) -> Result<(), OpenSearchError> {
    let number = |name| java_number::parse_double(&text(name)).unwrap_or_default();
    for (cancellation, rejection) in [
        (CPU_CANCELLATION, CPU_REJECTION),
        (MEMORY_CANCELLATION, MEMORY_REJECTION),
    ] {
        if number(cancellation) < number(rejection) {
            return Err(OpenSearchError::illegal_argument(format!(
                "{cancellation} value should not be less than {rejection}"
            )));
        }
    }
    Ok(())
}

/// The part of its limit on `resource` that a group may use until searches are refused, or `cancelled`.
pub(super) fn threshold(settings: &Store, resource: Resource, cancelled: bool) -> f64 {
    let name = match (resource, cancelled) {
        (Resource::Cpu, false) => CPU_REJECTION,
        (Resource::Cpu, true) => CPU_CANCELLATION,
        (_, false) => MEMORY_REJECTION,
        (_, true) => MEMORY_CANCELLATION,
    };
    java_number::parse_double(&settings.value(name)).unwrap_or(1.0)
}

#[cfg(test)]
mod tests;
