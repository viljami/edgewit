//! One run of a document-level monitor: each new document that matches a query is a finding, and an alert of each
//! trigger whose condition it meets.

use serde_json::{Value, json};

use super::{Found, MAX_ALERTS, Message, Outcome, Picked, ROOM, Room};
use crate::{
    action::{Action, Policy},
    alert::{Alert, Origin},
    condition::Condition,
    documents::{Documents, Query, finding::Finding, meets},
    limits,
    trigger::{Trigger, When},
};

/// The trigger that alerts about a failed run belong to, as in OpenSearch.
const NO_TRIGGER: &str = "NoOp trigger";

/// A document that matches queries.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub index: String,
    pub id: String,
    /// The places of the queries in the monitor.
    pub queries: Vec<usize>,
    /// What messages can say about it.
    pub sample: Value,
}

impl Seen {
    fn name(&self) -> String {
        format!("{}|{}", self.id, self.index)
    }

    fn queries<'a>(&self, input: &'a Documents) -> Vec<&'a Query> {
        let queries = self.queries.iter();
        queries.filter_map(|at| input.queries.get(*at)).collect()
    }
}

/// What the answer of a run shows as its input: the documents of each query, by its id.
#[must_use]
pub fn by_query(input: &Documents, seen: &[Seen]) -> Value {
    let mut found = json!({});
    for (at, query) in input.queries.iter().enumerate() {
        let documents = seen.iter().filter(|seen| seen.queries.contains(&at));
        let documents: Vec<String> = documents.map(Seen::name).collect();
        if !documents.is_empty() {
            found[&query.id] = json!(documents);
        }
    }
    found
}

/// How many documents one run of a monitor with so many `triggers` tells about, at most, so that it makes no more than
/// [`MAX_ALERTS`]. The next run goes on with the others.
#[must_use]
pub fn most_documents(triggers: usize) -> usize {
    MAX_ALERTS / triggers.max(1)
}

impl Found<'_> {
    /// What each trigger says to the documents `seen`, and the findings; `make_id` names them and the alerts.
    #[must_use]
    pub fn judge_documents(
        &self,
        input: &Documents,
        seen: &[Seen],
        make_id: &mut dyn FnMut() -> String,
    ) -> (Vec<Outcome>, Vec<Finding>) {
        let findings: Vec<Finding> = seen
            .iter()
            .map(|seen| self.finding(input, seen, make_id()))
            .collect();
        let room = Room {
            text: ROOM.into(),
            alerts: MAX_ALERTS.into(),
        };
        let mut outcomes = Vec::new();
        for trigger in &self.monitor.triggers {
            if let When::Documents { condition, .. } = &trigger.when {
                let picked = pick(condition, input, seen, &findings);
                outcomes.push(self.by_document(trigger, &picked, (make_id, &room)));
            }
        }
        (outcomes, findings)
    }

    fn finding(&self, input: &Documents, seen: &Seen, id: String) -> Finding {
        let queries: Vec<Value> = seen.queries(input).into_iter().map(Query::render).collect();
        let body = json!({
            "id": id,
            "related_doc_ids": [seen.id],
            "correlated_doc_ids": [seen.id],
            "monitor_id": self.id,
            "monitor_name": self.monitor.name,
            "index": seen.index,
            "queries": queries,
            "timestamp": self.now,
            "execution_id": self.execution,
        });
        Finding { id, body }
    }

    /// The alerts of `trigger` about the documents that it picked, and its messages about them.
    fn by_document(
        &self,
        trigger: &Trigger,
        picked: &[Picks<'_>],
        (make_id, room): (&mut dyn FnMut() -> String, &Room),
    ) -> Outcome {
        let alerts: Vec<Alert> = picked
            .iter()
            .map(|picks| {
                let mut alert = Alert::new(make_id(), self.origin(trigger), self.now);
                alert.finding_ids = vec![picks.finding.to_owned()];
                alert.related_doc_ids = vec![picks.seen.name()];
                alert
            })
            .collect();
        let models: Vec<Value> = alerts
            .iter()
            .zip(picked)
            .map(|(alert, picks)| picks.model(alert))
            .collect();
        let model = json!({"ctx": self.ctx(trigger, json!({"results": []}))});
        let actions = trigger.actions.iter().filter(|_| !alerts.is_empty());
        let messages =
            actions.flat_map(|action| self.about_documents(action, &models, &model, room));
        Outcome {
            id: trigger.id.clone(),
            name: trigger.name.clone(),
            fired: !alerts.is_empty(),
            error: None,
            picked: Picked::Documents(picked.iter().map(|picks| picks.seen.name()).collect()),
            messages: messages.collect(),
            alerts,
        }
    }

    /// The messages of `action` about `alerts`, which are all new: one for each, or one for all when it asks for that or
    /// there are many.
    fn about_documents(
        &self,
        action: &Action,
        alerts: &[Value],
        model: &Value,
        room: &Room,
    ) -> Vec<Message> {
        let message_about = |about: Vec<usize>| {
            let mut model = model.clone();
            model["ctx"]["alerts"] = about.iter().map(|at| alerts[*at].clone()).collect();
            room.message(action, &model, about, false, self.now)
        };
        let all = 0..alerts.len();
        if action.policy == Some(Policy::PerExecution) || alerts.len() > limits::get().messages {
            return vec![message_about(all.collect())];
        }
        all.map(|at| message_about(vec![at])).collect()
    }

    /// The alert that says why the run failed: `current`, which already tells about failures, or a new one.
    #[must_use]
    pub fn failure(
        &self,
        current: Option<&Alert>,
        why: &str,
        make_id: &mut dyn FnMut() -> String,
    ) -> Alert {
        let origin = Origin {
            monitor_id: self.id,
            monitor_version: self.version,
            monitor_name: &self.monitor.name,
            execution_id: self.execution,
            trigger_id: "",
            trigger_name: NO_TRIGGER,
            severity: "",
        };
        let new = || Alert::new(make_id(), origin, self.now);
        let mut alert = current.cloned().unwrap_or_else(new);
        alert.goes_on(Some(why), self.now);
        alert
    }
}

/// A document that a trigger picked.
struct Picks<'a> {
    seen: &'a Seen,
    queries: Vec<&'a Query>,
    /// The id of its finding.
    finding: &'a str,
}

impl Picks<'_> {
    /// What messages can say about its alert.
    fn model(&self, alert: &Alert) -> Value {
        let queries = self.queries.iter();
        let queries: Vec<Value> = queries
            .map(|query| json!({"id": query.id, "name": query.name, "tags": query.tags}))
            .collect();
        let mut model = alert.model();
        model["finding_ids"] = json!(self.finding);
        model["related_doc_ids"] = json!(self.seen.name());
        model["associated_queries"] = json!(queries);
        model["sample_documents"] = json!([self.seen.sample]);
        model
    }
}

/// The documents of `seen` that `condition` holds for, with their `findings`.
fn pick<'a>(
    condition: &Condition,
    input: &'a Documents,
    seen: &'a [Seen],
    findings: &'a [Finding],
) -> Vec<Picks<'a>> {
    let picks = seen.iter().zip(findings).map(|(seen, finding)| Picks {
        seen,
        queries: seen.queries(input),
        finding: &finding.id,
    });
    picks
        .filter(|picks| meets(condition, &picks.queries))
        .collect()
}

#[cfg(test)]
mod tests;
