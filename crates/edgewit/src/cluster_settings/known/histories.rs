//! How the histories of alerts, findings and comments are rolled over (ADR 0463).

use edgewit_alerting::limits::histories::{ALERTS, COMMENTS, FINDINGS};

use super::Kind;

/// These settings, with OpenSearch 3.10.1's defaults.
pub(super) const KNOWN: &[(&str, Kind, &str)] = &[
    ("plugins.alerting.alert_history_enabled", Kind::Bool, "true"),
    (ALERTS.most, Kind::AtLeast(i64::MIN), "1000"),
    (ALERTS.oldest, Kind::Length, "30d"),
    (ALERTS.every, Kind::Length, "12h"),
    (ALERTS.kept, Kind::Length, "60d"),
    ("plugins.alerting.alert_finding_enabled", Kind::Bool, "true"),
    (FINDINGS.most, Kind::AtLeast(0), "1000"),
    (FINDINGS.oldest, Kind::Length, "30d"),
    (FINDINGS.every, Kind::Length, "12h"),
    (FINDINGS.kept, Kind::Length, "60d"),
    (COMMENTS.most, Kind::AtLeast(0), "1000"),
    (COMMENTS.oldest, Kind::Length, "30d"),
    (COMMENTS.every, Kind::Length, "12h"),
    (COMMENTS.kept, Kind::Length, "60d"),
];
