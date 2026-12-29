//! What the cluster settings of alerting allow (ADR 0448).
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/settings/>

use std::{
    sync::{PoisonError, RwLock},
    time::Duration,
};

use edgewit_core::units;

use crate::{Refusal, trigger::Trigger};

/// How many monitors there may be.
pub const MONITORS: &str = "plugins.alerting.monitor.max_monitors";
/// How many triggers a monitor or a workflow may have.
pub const TRIGGERS: &str = "plugins.alerting.monitor.max_triggers";
/// How long the messages of a monitor's action may wait for each other.
pub const THROTTLE: &str = "plugins.alerting.action_throttle_max_value";
/// How many alerts of a trigger get a message each: more of them share one. `-1` is no limit.
pub const MESSAGES: &str = "plugins.alerting.max_actionable_alert_count";
/// How long a run waits for its search.
pub const PATIENCE: &str = "plugins.alerting.input_timeout";
/// Whether alerts are kept when they are over.
pub const HISTORY: &str = "plugins.alerting.alert_history_enabled";
/// How long alerts are kept after they are over.
pub const ALERTS_KEPT: &str = "plugins.alerting.alert_history_retention_period";
/// How long findings are kept.
pub const FINDINGS_KEPT: &str = "plugins.alerting.finding_history_retention_period";
/// How long comments are kept.
pub const COMMENTS_KEPT: &str = "plugins.alerting.comments_history_retention_period";

/// How many triggers a monitor may have that asks with PPL.
pub const PPL_TRIGGERS: &str = "plugins.alerting.monitor.max_ppl_triggers";
/// How long a run waits for each of its PPL queries.
pub const PPL_PATIENCE: &str = "plugins.alerting.ppl_query_max_execution_duration";
/// How long the PPL query of a monitor may be.
pub const PPL_QUERY: &str = "plugins.alerting.ppl_monitor_max_query_length";
/// How many rows of it are looked at.
pub const PPL_ROWS: &str = "plugins.alerting.ppl_query_results_max_datarows";
/// How long the answer with its rows may be for messages and alerts to show them.
pub const PPL_SHOWN: &str = "plugins.alerting.ppl_query_results_max_size";
/// How long the templates of its messages may be.
pub const PPL_SUBJECT: &str = "plugins.alerting.notification_subject_source_max_length";
pub const PPL_MESSAGE: &str = "plugins.alerting.notification_message_source_max_length";

const DAY: Duration = Duration::from_secs(86_400);

/// The values of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub monitors: usize,
    pub triggers: usize,
    pub throttle: Duration,
    pub messages: usize,
    pub patience: Duration,
    pub keeps_history: bool,
    pub alerts_kept: Duration,
    pub findings_kept: Duration,
    pub comments_kept: Duration,
    pub ppl_triggers: usize,
    pub ppl_patience: Duration,
    pub ppl_query: usize,
    pub ppl_rows: usize,
    pub ppl_shown: usize,
    pub ppl_subject: usize,
    pub ppl_message: usize,
}

/// OpenSearch's defaults.
pub const DEFAULT: Limits = Limits {
    monitors: 1000,
    triggers: 10,
    throttle: DAY,
    messages: 50,
    patience: Duration::from_secs(30),
    keeps_history: true,
    alerts_kept: DAY.saturating_mul(60),
    findings_kept: DAY.saturating_mul(60),
    comments_kept: DAY.saturating_mul(60),
    ppl_triggers: 10,
    ppl_patience: Duration::from_secs(30),
    ppl_query: 2000,
    ppl_rows: 10_000,
    ppl_shown: 3000,
    ppl_subject: 1000,
    ppl_message: 3000,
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
        let time = |name, default| {
            let read = units::time_value(name, &value(name)).ok().flatten();
            read.unwrap_or(default)
        };
        let number = |name, default| value(name).parse().unwrap_or(default);
        // Below zero there is no monitor that fits.
        let monitors = value(MONITORS).parse::<i64>();
        Self {
            monitors: monitors.map_or(DEFAULT.monitors, |most| usize::try_from(most).unwrap_or(0)),
            triggers: number(TRIGGERS, DEFAULT.triggers),
            throttle: time(THROTTLE, DEFAULT.throttle),
            messages: match value(MESSAGES).parse::<i64>() {
                Ok(most) => usize::try_from(most).unwrap_or(usize::MAX),
                Err(_) => DEFAULT.messages,
            },
            patience: time(PATIENCE, DEFAULT.patience),
            keeps_history: value(HISTORY) != "false",
            alerts_kept: time(ALERTS_KEPT, DEFAULT.alerts_kept),
            findings_kept: time(FINDINGS_KEPT, DEFAULT.findings_kept),
            comments_kept: time(COMMENTS_KEPT, DEFAULT.comments_kept),
            ppl_triggers: number(PPL_TRIGGERS, DEFAULT.ppl_triggers),
            ppl_patience: time(PPL_PATIENCE, DEFAULT.ppl_patience),
            ppl_query: number(PPL_QUERY, DEFAULT.ppl_query),
            ppl_rows: number(PPL_ROWS, DEFAULT.ppl_rows),
            ppl_shown: number(PPL_SHOWN, DEFAULT.ppl_shown),
            ppl_subject: number(PPL_SUBJECT, DEFAULT.ppl_subject),
            ppl_message: number(PPL_MESSAGE, DEFAULT.ppl_message),
        }
    }

    /// Refuses more triggers than the settings allow.
    ///
    /// # Errors
    ///
    /// There are more.
    pub fn check_count(&self, triggers: &[Trigger]) -> Result<(), Refusal> {
        if triggers.len() <= self.triggers {
            return Ok(());
        }
        Err(Refusal::bad(format!(
            "The current cluster settings only allow up to {} triggers per monitor.",
            self.triggers
        )))
    }

    /// Refuses an action of `triggers` whose messages would wait for longer than the settings allow.
    ///
    /// # Errors
    ///
    /// There is one.
    pub fn check_throttles(&self, triggers: &[Trigger]) -> Result<(), Refusal> {
        let most = i64::try_from(self.throttle.as_millis()).unwrap_or(i64::MAX);
        let mut waits = triggers
            .iter()
            .flat_map(|trigger| &trigger.actions)
            .filter_map(|action| action.throttle);
        if waits.any(|minutes| minutes.saturating_mul(60_000) > most) {
            return Err(Refusal::bad(format!(
                "Can only set throttle period less than or equal to {}",
                units::time_text(most)
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
