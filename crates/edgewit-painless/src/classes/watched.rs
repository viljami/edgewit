//! What OpenSearch's alerting shows the condition of a trigger: the monitor, the trigger, the alert that it has, and what the
//! monitor found.

use super::{Listed, facts::fact};

/// `ctx`: the monitor, the trigger, what the monitor found, the time that it looked at, the alert that is open, and what went
/// wrong.
pub const CTX: &str = "org.opensearch.alerting.script.QueryLevelTriggerExecutionContext";
/// Its id, version and name, and whether it is on.
pub const MONITOR: &str = "org.opensearch.commons.alerting.model.Monitor";
/// Its id, name, severity and actions.
pub const TRIGGER: &str = "org.opensearch.commons.alerting.model.Trigger";
/// An action, of which scripts can read nothing.
pub const ACTION: &str = "org.opensearch.commons.alerting.model.action.Action";
/// What is around an alert: the alert.
pub const ALERT_CONTEXT: &str = "org.opensearch.alerting.model.AlertContext";
/// Its id and version, and whether somebody takes care of it.
pub const ALERT: &str = "org.opensearch.commons.alerting.model.Alert";

const ONLY: Listed = Listed {
    within: Some("trigger"),
    ..Listed::PLAIN
};

pub(super) const CLASSES: &[Listed] = &[
    Listed {
        name: CTX,
        has: &[
            ("Monitor getMonitor()", |_, of| fact(of, 0)),
            ("Trigger getTrigger()", |_, of| fact(of, 1)),
            ("List getResults()", |_, of| fact(of, 2)),
            ("Instant getPeriodStart()", |_, of| fact(of, 3)),
            ("Instant getPeriodEnd()", |_, of| fact(of, 4)),
            ("AlertContext getAlert()", |_, of| fact(of, 5)),
            ("Exception getError()", |_, of| fact(of, 6)),
        ],
        ..ONLY
    },
    Listed {
        name: MONITOR,
        has: &[
            ("String getId()", |_, of| fact(of, 0)),
            ("long getVersion()", |_, of| fact(of, 1)),
            ("String getName()", |_, of| fact(of, 2)),
            ("boolean getEnabled()", |_, of| fact(of, 3)),
        ],
        ..ONLY
    },
    Listed {
        name: TRIGGER,
        has: &[
            ("String getId()", |_, of| fact(of, 0)),
            ("String getName()", |_, of| fact(of, 1)),
            ("String getSeverity()", |_, of| fact(of, 2)),
            ("List getActions()", |_, of| fact(of, 3)),
        ],
        ..ONLY
    },
    Listed {
        name: ALERT_CONTEXT,
        has: &[("Alert getAlert()", |_, of| fact(of, 0))],
        ..ONLY
    },
    Listed {
        name: ALERT,
        has: &[
            ("String getId()", |_, of| fact(of, 0)),
            ("long getVersion()", |_, of| fact(of, 1)),
            ("boolean isAcknowledged()", |_, of| fact(of, 2)),
        ],
        ..ONLY
    },
];
