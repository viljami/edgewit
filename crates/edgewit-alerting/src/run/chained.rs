//! One run of a workflow, after its monitors ran: which of its triggers fire, what they say, and what its alerts become.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{MAX_ALERTS, Outcome, Picked, ROOM, Room};
use crate::{
    alert::{Alert, State},
    time,
    trigger::When,
    workflow::Workflow,
};

/// What a run of a workflow has before its triggers are looked at.
#[derive(Debug, Clone)]
pub struct Chain<'a> {
    pub workflow: &'a Workflow,
    pub id: &'a str,
    pub version: u64,
    pub execution: &'a str,
    /// The monitors in the order in which they ran.
    pub ran: &'a [Ran],
    pub start: i64,
    pub now: i64,
}

/// What the run of one of its monitors came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    /// Its id.
    pub monitor: String,
    /// What `_execute` answers to it.
    pub answer: Value,
    /// The ids of its alerts.
    pub alerts: Vec<String>,
}

impl Chain<'_> {
    /// What each trigger says to what the monitors found. `open` are the workflow's alerts that are not over; `make_id`
    /// names new ones.
    #[must_use]
    pub fn judge(&self, open: &[Alert], make_id: &mut dyn FnMut() -> String) -> Vec<Outcome> {
        let room = Room {
            text: ROOM.into(),
            alerts: MAX_ALERTS.into(),
        };
        let mut model = json!({"ctx": self.ctx()});
        let mut outcomes = Vec::new();
        for trigger in &self.workflow.triggers {
            let When::Monitors { condition, .. } = &trigger.when else {
                continue;
            };
            let found = |ran: &&Ran| !ran.alerts.is_empty();
            let fired = condition
                .holds(&|_, id| self.ran.iter().filter(found).any(|ran| ran.monitor == id));
            let named = self.ran.iter().filter(|ran| condition.names(&ran.monitor));
            let named: Vec<String> = named.flat_map(|ran| ran.alerts.iter().cloned()).collect();
            model["ctx"]["results"]["triggerResults"][&trigger.id] = json!({
                "triggerName": trigger.name,
                "triggered": fired,
                "associatedAlertIds": named,
            });
            let current = open.iter().find(|alert| alert.trigger_id == trigger.id);
            let is_quiet = current.is_some_and(|alert| alert.state == State::Acknowledged);
            let alert = if fired {
                let new = || Alert::of_workflow(make_id(), self, trigger, named);
                let mut alert = current.cloned().unwrap_or_else(new);
                if !is_quiet {
                    alert.goes_on(None, self.now);
                }
                Some(alert)
            } else {
                current.cloned().map(|mut alert| {
                    alert.ends(State::Completed, self.now);
                    alert
                })
            };
            let actions = trigger.actions.iter().filter(|_| fired && !is_quiet);
            let messages = actions.map(|action| {
                let waits =
                    action.waits(current.and_then(|alert| alert.told(&action.id)), self.now);
                room.message(action, &model, vec![0], waits, self.now)
            });
            outcomes.push(Outcome {
                id: trigger.id.clone(),
                name: trigger.name.clone(),
                fired,
                error: None,
                picked: Picked::Monitors,
                messages: messages.collect(),
                alerts: alert.into_iter().collect(),
            });
        }
        outcomes
    }

    /// What messages can say, by the names that OpenSearch has for it.
    fn ctx(&self) -> Value {
        let found = self.ran.iter().filter(|ran| !ran.alerts.is_empty());
        let alerts: BTreeMap<&str, &[String]> = found
            .map(|ran| (ran.monitor.as_str(), ran.alerts.as_slice()))
            .collect();
        let generating: Vec<&&str> = alerts.keys().collect();
        let results: Vec<Value> = self.ran.iter().map(|ran| result(&ran.answer)).collect();
        json!({
            "monitor": self.workflow.model(self.id, self.version),
            "results": {
                "workflowId": self.id,
                "workflowName": self.workflow.name,
                "executionId": self.execution,
                "monitorRunResults": results,
                "triggerResults": {},
                "error": null,
            },
            "periodStart": time(self.start),
            "error": null,
            "alertGeneratingMonitors": generating,
            "monitorIdToAlertIdsMap": alerts,
        })
    }

    /// The answer of `_execute` to a run with these `outcomes`, which ended at `end`.
    #[must_use]
    pub fn answer(&self, outcomes: &[Outcome], end: i64) -> Value {
        let mut room = ROOM;
        let triggers = outcomes
            .iter()
            .map(|outcome| (outcome.id.clone(), outcome.render(&mut room)));
        let triggers: Map<String, Value> = triggers.collect();
        let results: Vec<&Value> = self.ran.iter().map(|ran| &ran.answer).collect();
        json!({
            "execution_id": self.execution,
            "workflow_name": self.workflow.name,
            "workflow_id": self.id,
            "trigger_results": triggers,
            "monitor_run_results": results,
            "execution_start_time": time(self.start),
            "execution_end_time": time(end),
            "error": null,
        })
    }
}

/// The answer of a monitor's run as messages name its parts.
fn result(answer: &Value) -> Value {
    let triggers = answer["trigger_results"].as_object().into_iter().flatten();
    let triggers = triggers.map(|(id, trigger)| {
        let mut shown = json!({"triggerName": trigger["name"], "error": trigger["error"]});
        for field in ["triggered", "triggeredDocs"] {
            if let Some(value) = trigger.get(field) {
                shown[field] = value.clone();
            }
        }
        (id.clone(), shown)
    });
    let triggers: Map<String, Value> = triggers.collect();
    json!({
        "monitorName": answer["monitor_name"],
        "periodStart": answer["period_start"],
        "periodEnd": answer["period_end"],
        "error": answer["error"],
        "inputResults": {
            "results": answer["input_results"]["results"],
            "error": answer["input_results"]["error"],
        },
        "triggerResults": triggers,
    })
}

#[cfg(test)]
mod tests;
