//! The `notification` action of a policy (ADR 0305): a message to a channel, or to the address in the policy itself.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    calls::Channels,
    managed::{Managed, Step},
    run::{count_failure, message},
    script::Script,
};

const STEP: &str = "attempt_notification";

/// The title of every message, which is a mail's subject.
const TITLE: &str = "Index Management-ISM-Notification Action";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub to: Target,
    /// The template of the text.
    pub template: Script,
}

/// Where a message goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// The id of a channel of `_plugins/_notifications`.
    Channel(String),
    /// An address that the policy holds, by its type: `slack`, `chime` or `custom_webhook`.
    Destination(String, Map<String, Value>),
}

impl Notification {
    pub(super) fn render(&self) -> Value {
        let mut body = json!({"message_template": self.template.render()});
        match &self.to {
            Target::Channel(id) => body["channel"] = json!({"id": id}),
            Target::Destination(kind, address) => body["destination"] = json!({kind: address}),
        }
        body
    }
}

/// Sends the message about the index `name`. A failure is tried again on the next runs, up to `retries` times.
pub(super) fn run(
    name: &str,
    managed: &mut Managed,
    action: &Notification,
    retries: u64,
    now_ms: i64,
    channels: &dyn Channels,
) {
    let text = action.template.text(managed.explain(name, false));
    let sent = text
        .map_err(|why| why.reason)
        .and_then(|text| channels.notify(&action.to, TITLE, &text));
    let status = if sent.is_ok() { "completed" } else { "failed" };
    managed.step = Some(Step {
        name: STEP.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    match sent {
        Ok(()) => managed.info = message(&format!("Successfully sent notification [index={name}]")),
        Err(cause) => {
            managed.info = message(&format!("Failed to send notification [index={name}]"));
            managed.info.insert("cause".to_owned(), json!(cause));
            count_failure(managed, retries);
        }
    }
}
