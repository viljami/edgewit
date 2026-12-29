//! What a run of a trigger comes to.

use serde_json::{Map, Value, json};

use super::message::{Fate, Message};
use crate::{
    alert::{Alert, State},
    buckets::Bucket,
};

/// What a trigger found.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) fired: bool,
    pub(super) error: Option<String>,
    pub(super) picked: Picked,
    /// The alerts as they are after the run.
    pub alerts: Vec<Alert>,
    pub messages: Vec<Message>,
}

/// What a trigger looks at one by one, and picked.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Picked {
    /// Nothing: it looks at the whole result.
    Whole,
    /// Clusters, where it looks at the state of some.
    Clusters(Vec<String>),
    /// Rows, of those with a condition of its own.
    Rows(Vec<Value>),
    /// Nothing: it looks at which monitors found something.
    Monitors,
    /// Buckets of the aggregation that is named.
    Buckets(String, Vec<Bucket>),
    /// Documents, as `<id>|<index>`.
    Documents(Vec<String>),
}

impl Outcome {
    /// Notes in the alerts what became of the messages.
    pub fn settle(&mut self) {
        for message in &self.messages {
            let at = match &message.fate {
                Fate::Sent(at, _) | Fate::Failed(at, _) => Some(*at),
                Fate::Waits | Fate::Ready => None,
            };
            for about in &message.about {
                if let Some(alert) = self.alerts.get_mut(*about) {
                    alert.tell(&message.action, at);
                    if at.is_some() {
                        alert.last_notification_time = at;
                    }
                }
            }
        }
    }

    /// Leaves the alerts that it opened to the workflow `id`, and says nothing itself.
    #[must_use]
    pub fn audited(&mut self, id: &str) -> Vec<Alert> {
        self.messages.clear();
        let alerts = self.alerts.drain(..);
        let opened = alerts.filter(|alert| alert.state == State::Active);
        opened.map(|alert| alert.audited(id)).collect()
    }

    pub(super) fn render(&self, room: &mut usize) -> Value {
        match &self.picked {
            Picked::Whole | Picked::Clusters(_) | Picked::Rows(_) | Picked::Monitors => {
                let messages = self.messages.iter();
                let actions: Map<String, Value> = messages
                    .map(|message| (message.action.clone(), message.render(room)))
                    .collect();
                let mut shown = json!({
                    "name": self.name,
                    "triggered": self.fired,
                    "action_results": actions,
                    "error": self.error,
                });
                match &self.picked {
                    Picked::Rows(rows) => shown["ppl_query_results"] = json!(rows),
                    Picked::Clusters(names) => {
                        let fired = names.iter().map(|name| json!({name: {"triggered": true}}));
                        shown["cluster_results"] = fired.collect();
                    }
                    Picked::Whole => shown["ppl_query_results"] = json!([]),
                    _ => {}
                }
                shown
            }
            Picked::Buckets(parent, buckets) => {
                let content =
                    |bucket: &Bucket| json!({"agg_alert_content": bucket.content(parent)});
                let picked: Map<String, Value> = buckets
                    .iter()
                    .map(|bucket| (bucket.id(), content(bucket)))
                    .collect();
                json!({
                    "name": self.name,
                    "agg_result_buckets": picked,
                    "action_results": self.told(room, Alert::key),
                    "error": self.error,
                })
            }
            Picked::Documents(documents) => json!({
                "name": self.name,
                "triggeredDocs": documents,
                "action_results": self.told(room, |alert| alert.id.clone()),
                "error": self.error,
            }),
        }
    }

    /// The messages by the names of the alerts they are about, and by their actions.
    fn told(&self, room: &mut usize, name: impl Fn(&Alert) -> String) -> Value {
        let mut actions = json!({});
        for message in &self.messages {
            for about in &message.about {
                actions[name(&self.alerts[*about])][&message.action] = message.render(room);
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests;
