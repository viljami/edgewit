//! The names that settings had in Open Distro, before there was OpenSearch (ADR 0460). A setting whose name of today says
//! nothing has the value of the old one.

use super::Kind;

/// Those of today start with this, the old ones with the other.
const TODAY: &str = "plugins.";
const BEFORE: &str = "opendistro.";

/// The old names, with OpenSearch 3.10.1's defaults.
pub(super) const KNOWN: &[(&str, Kind, &str)] = &[
    (
        "opendistro.alerting.action_throttle_max_value",
        Kind::Length,
        "24h",
    ),
    (
        "opendistro.alerting.alert_history_enabled",
        Kind::Bool,
        "true",
    ),
    (
        "opendistro.alerting.alert_history_max_age",
        Kind::Length,
        "30d",
    ),
    (
        "opendistro.alerting.alert_history_max_docs",
        Kind::AtLeast(0),
        "1000",
    ),
    (
        "opendistro.alerting.alert_history_rollover_period",
        Kind::Length,
        "12h",
    ),
    (
        "opendistro.alerting.alert_history_retention_period",
        Kind::Length,
        "60d",
    ),
    (
        "opendistro.alerting.filter_by_backend_roles",
        Kind::Bool,
        "false",
    ),
    ("opendistro.alerting.input_timeout", Kind::Length, "30s"),
    (
        "opendistro.alerting.monitor.max_monitors",
        Kind::Int(i32::MIN),
        "1000",
    ),
    (
        "opendistro.index_state_management.enabled",
        Kind::Bool,
        "true",
    ),
    (
        "opendistro.index_state_management.history.enabled",
        Kind::Bool,
        "true",
    ),
    (
        "opendistro.index_state_management.history.max_docs",
        Kind::AtLeast(0),
        "2500000",
    ),
    (
        "opendistro.index_state_management.history.max_age",
        Kind::Length,
        "24h",
    ),
    (
        "opendistro.index_state_management.history.rollover_check_period",
        Kind::Length,
        "8h",
    ),
    (
        "opendistro.index_state_management.history.rollover_retention_period",
        Kind::Length,
        "30d",
    ),
    (
        "opendistro.index_state_management.history.number_of_shards",
        Kind::Int(i32::MIN),
        "1",
    ),
    (
        "opendistro.index_state_management.history.number_of_replicas",
        Kind::Int(i32::MIN),
        "1",
    ),
    (
        "opendistro.index_state_management.job_interval",
        Kind::Int(1),
        "5",
    ),
    (
        "opendistro.index_state_management.restricted_index_pattern",
        Kind::Expression,
        r"\.opendistro_security|\.kibana.*|\.opendistro-ism-config",
    ),
    ("opendistro.rollup.enabled", Kind::Bool, "true"),
    ("opendistro.rollup.search.enabled", Kind::Bool, "true"),
];

/// The old name of the setting `name`, if it has one.
pub fn of(name: &str) -> Option<&'static str> {
    let rest = name.strip_prefix(TODAY)?;
    let mut old = KNOWN.iter().map(|(old, ..)| *old);
    old.find(|old| old.strip_prefix(BEFORE) == Some(rest))
}

#[cfg(test)]
mod tests;
