//! What a node does by itself when a disk fills up or fails, a statement does not end, or much is asked at once (ADR 0471).

use super::Kind;
use crate::{
    cluster::disk::full, disk_health, notifications::limits as notifications, ql,
    security::switches, snapshot_limit, tasks::stopped,
};

/// These settings, with OpenSearch 3.10.1's defaults.
pub(super) const KNOWN: &[(&str, Kind, &str)] = &[
    (switches::EMPTY_LIFTS, Kind::Bool, "false"),
    (switches::WRITES_BLOCKED, Kind::Bool, "false"),
    (full::AUTO_RELEASE, Kind::Bool, "true"),
    (disk_health::ENABLED, Kind::Bool, "true"),
    (disk_health::TIMEOUT, Kind::Within(1, u64::MAX), "60s"),
    (disk_health::SLOW, Kind::Within(1, u64::MAX), "5s"),
    (stopped::ENABLED, Kind::Bool, "true"),
    // OpenSearch takes a number below 0 and then has no cluster manager until it restarts.
    (stopped::DURATION, Kind::AtLeast(0), "10000"),
    (snapshot_limit::SETTING, Kind::Int(1), "1000"),
    (ql::patience::SETTING, Kind::Length, "300s"),
    (notifications::TITLE, Kind::Int(1), "99"),
    (notifications::TEXT, Kind::Int(1), "16384"),
    // Edgewit sends texts only.
    (notifications::HTML, Kind::Off, "false"),
];
