//! When the histories of alerts, findings and comments are rolled over, and how long they are kept (ADR 0463).

use std::time::Duration;

use edgewit_core::rolling::{Names, Rolling};

pub const ALERTS: Names = Names {
    enabled: Some("plugins.alerting.alert_history_enabled"),
    most: "plugins.alerting.alert_history_max_docs",
    oldest: "plugins.alerting.alert_history_max_age",
    every: "plugins.alerting.alert_history_rollover_period",
    kept: "plugins.alerting.alert_history_retention_period",
};

/// Two of them are about a `finding_history`, and three about an `alert_finding`: so are they in OpenSearch.
pub const FINDINGS: Names = Names {
    enabled: Some("plugins.alerting.alert_finding_enabled"),
    most: "plugins.alerting.alert_finding_max_docs",
    oldest: "plugins.alerting.finding_history_max_age",
    every: "plugins.alerting.alert_finding_rollover_period",
    kept: "plugins.alerting.finding_history_retention_period",
};

pub const COMMENTS: Names = Names {
    enabled: None,
    most: "plugins.alerting.comments_history_max_docs",
    oldest: "plugins.alerting.comments_history_max_age",
    every: "plugins.alerting.comments_history_rollover_period",
    kept: "plugins.alerting.comments_history_retention_period",
};

const HOUR: Duration = Duration::from_secs(60 * 60);

/// What OpenSearch does with all three.
pub(super) const DEFAULT: Rolling = Rolling {
    enabled: true,
    most: 1000,
    oldest: HOUR.saturating_mul(24 * 30),
    every: HOUR.saturating_mul(12),
    kept: HOUR.saturating_mul(24 * 60),
};
