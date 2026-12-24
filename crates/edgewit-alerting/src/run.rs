//! One run of a monitor, between its search and its messages: which triggers fire, what the messages say, and what the
//! alerts become.

use std::cell::Cell;

use edgewit_core::date_render;
use serde_json::{Map, Value, json};

use crate::{
    action::{Action, Category, Policy},
    alert::{Alert, Origin, State},
    buckets::{Bucket, Selector},
    monitor::Monitor,
    template::{LONGEST, Template},
    trigger::{Trigger, When},
};

/// The subject of a message without one.
const TITLE: &str = "Alerting-Notification Action";

/// The most alerts that a monitor has at once.
pub const MAX_ALERTS: usize = 10_000;

/// With more alerts than this, a trigger sends one message about all of them, as in OpenSearch.
const MAX_MESSAGES: usize = 50;

/// How many bytes all messages of a run have together, and again in the answer, which repeats a message for each bucket
/// it is about.
const ROOM: usize = 16 * LONGEST;

/// What a run has before its triggers are looked at.
#[derive(Debug, Clone)]
pub struct Found<'a> {
    pub monitor: &'a Monitor,
    pub id: &'a str,
    pub version: u64,
    pub execution: &'a str,
    pub start: i64,
    pub end: i64,
    /// The answer of the search or API, or why there is none.
    pub result: Result<Value, String>,
    pub now: i64,
}

/// What a trigger found.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    id: String,
    name: String,
    fired: bool,
    error: Option<String>,
    /// The buckets that fired, of a bucket-level trigger.
    buckets: Option<(String, Vec<Bucket>)>,
    /// The alerts as they are after the run.
    pub alerts: Vec<Alert>,
    pub messages: Vec<Message>,
}

/// A message about the alerts at `about` in [`Outcome::alerts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub action: String,
    name: String,
    pub channel: String,
    subject: Option<String>,
    pub text: String,
    pub about: Vec<usize>,
    pub fate: Fate,
}

/// What became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// Still to be sent.
    Ready,
    /// Not sent, because another was sent a short while ago.
    Waits,
    /// Sent at the time, with what the channel answered; `None` when it was only tried.
    Sent(i64, Option<String>),
    Failed(i64, String),
}

impl Message {
    #[must_use]
    pub fn title(&self) -> &str {
        self.subject
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(TITLE)
    }

    /// As the answer shows it, with the text while there is `room`.
    fn render(&self, room: &mut usize) -> Value {
        let mut output = json!({});
        let (at, error) = match &self.fate {
            Fate::Ready | Fate::Waits => (None, None),
            Fate::Sent(at, answer) => {
                let subject = self.subject.as_deref().unwrap_or("");
                if let Some(left) = room.checked_sub(subject.len() + self.text.len()) {
                    *room = left;
                    output = json!({"subject": subject, "message": self.text});
                }
                if let Some(answer) = answer {
                    output["messageId"] = json!(answer);
                }
                (Some(at), None)
            }
            Fate::Failed(at, error) => (Some(at), Some(error)),
        };
        json!({
            "id": self.action,
            "name": self.name,
            "output": output,
            "throttled": self.fate == Fate::Waits,
            "executionTime": at,
            "error": error,
        })
    }
}

/// What a run may still use.
struct Room {
    /// Bytes of messages.
    text: Cell<usize>,
    alerts: Cell<usize>,
}

impl Room {
    fn render(&self, template: &Template, model: &Value) -> Result<String, String> {
        let most = LONGEST.min(self.text.get());
        let text = template.render(model, most);
        let used = text.as_ref().map_or(most, String::len);
        self.text.set(self.text.get() - used);
        text
    }
}

/// What the messages of a bucket-level trigger can say.
struct Model {
    value: Value,
    /// The alerts it is about now.
    about: Option<Vec<usize>>,
}

impl Model {
    /// Makes it about the alerts at `about` of `alerts`, which are in `groups`.
    fn turn_to(&mut self, about: &[usize], alerts: &[Alert], groups: &[Category]) {
        if self.about.as_deref() == Some(about) {
            return;
        }
        for (name, wanted) in [
            ("newAlerts", Category::New),
            ("dedupedAlerts", Category::Deduped),
            ("completedAlerts", Category::Completed),
        ] {
            let of_group = about.iter().filter(|at| groups[**at] == wanted);
            self.value["ctx"][name] = of_group.map(|at| alerts[*at].model()).collect();
        }
        self.about = Some(about.to_vec());
    }
}

impl Found<'_> {
    /// What each trigger says to the result. `open` are the monitor's alerts that are not over; `make_id` names new
    /// ones.
    #[must_use]
    pub fn judge(&self, open: &[Alert], make_id: &mut dyn FnMut() -> String) -> Vec<Outcome> {
        let room = Room {
            text: Cell::new(ROOM),
            alerts: Cell::new(MAX_ALERTS),
        };
        let triggers = self.monitor.triggers.iter();
        triggers
            .map(|trigger| {
                let of_trigger =
                    |alert: &&Alert| alert.trigger_id == trigger.id && !alert.is_over();
                let open: Vec<&Alert> = open.iter().filter(of_trigger).collect();
                match &trigger.when {
                    When::Results { condition, source } => {
                        let current = open.first().copied();
                        let alert = json!({"alert": current.map(Alert::model)});
                        let model = json!({"ctx": self.ctx(trigger, alert)});
                        let holds = condition
                            .holds(&model["ctx"])
                            .map_err(|failure| format!("{source}\n{}", failure.cause().1));
                        self.whole(trigger, &model, holds, current, (make_id, &room))
                    }
                    When::Buckets(selector) => {
                        self.by_bucket(trigger, selector, &open, (make_id, &room))
                    }
                }
            })
            .collect()
    }

    /// The model of conditions and messages, with `more` in `ctx`.
    fn ctx(&self, trigger: &Trigger, more: Value) -> Value {
        let time = |at| date_render::render("strict_date_time", at);
        let mut ctx = json!({
            "monitor": self.monitor.model(self.id, self.version),
            "trigger": trigger.model(),
            "results": self.result.as_ref().ok().into_iter().collect::<Vec<_>>(),
            "periodStart": time(self.start),
            "periodEnd": time(self.end),
            "error": self.result.as_ref().err(),
        });
        if let (Some(ctx), Value::Object(more)) = (ctx.as_object_mut(), more) {
            ctx.extend(more);
        }
        ctx
    }

    fn origin<'a>(&'a self, trigger: &'a Trigger) -> Origin<'a> {
        Origin {
            monitor_id: self.id,
            monitor_version: self.version,
            monitor_name: &self.monitor.name,
            execution_id: self.execution,
            trigger_id: &trigger.id,
            trigger_name: &trigger.name,
            severity: &trigger.severity,
        }
    }

    /// A trigger over the whole result, whose condition `holds` or not. One that cannot tell fires.
    fn whole(
        &self,
        trigger: &Trigger,
        model: &Value,
        holds: Result<bool, String>,
        current: Option<&Alert>,
        (make_id, room): (&mut dyn FnMut() -> String, &Room),
    ) -> Outcome {
        let fired = *holds.as_ref().unwrap_or(&true);
        let failed = |what: &str, why: &String| format!("Failed {what}:\n{why}");
        let error = match (&self.result, &holds) {
            (Err(why), _) => Some(failed("fetching inputs", why)),
            (_, Err(why)) => Some(failed("evaluating trigger", why)),
            _ => None,
        };
        let is_known = current.is_some_and(|alert| alert.state == State::Acknowledged);
        let is_quiet = is_known && error.is_none();
        let mut alerts = Vec::new();
        if fired || error.is_some() {
            let mut alert = current
                .cloned()
                .unwrap_or_else(|| Alert::new(make_id(), self.origin(trigger), self.now));
            if !is_quiet {
                alert.goes_on(error.as_deref(), self.now);
            }
            alerts.push(alert);
        } else if let Some(current) = current {
            let mut alert = current.clone();
            alert.ends(State::Completed, self.now);
            alerts.push(alert);
        }
        let actions = trigger.actions.iter().filter(|_| fired && !is_quiet);
        let messages = actions.map(|action| {
            let waits = action.waits(current.and_then(|alert| alert.told(&action.id)), self.now);
            self.message(action, model, vec![0], waits, room)
        });
        Outcome {
            id: trigger.id.clone(),
            name: trigger.name.clone(),
            fired,
            error: holds.err(),
            buckets: None,
            messages: messages.collect(),
            alerts,
        }
    }

    /// A trigger over buckets. One that cannot tell leaves its alerts as they are, and says so once.
    fn by_bucket(
        &self,
        trigger: &Trigger,
        selector: &Selector,
        open: &[&Alert],
        (make_id, room): (&mut dyn FnMut() -> String, &Room),
    ) -> Outcome {
        let picked = self
            .result
            .clone()
            .and_then(|answer| selector.pick(&answer))
            .and_then(|buckets| {
                let left = room.alerts.get().checked_sub(buckets.len());
                room.alerts.set(left.ok_or_else(|| {
                    format!("the monitor would have more than {MAX_ALERTS} alerts")
                })?);
                Ok(buckets)
            });
        let mut alerts = Vec::new();
        let mut groups: Vec<Category> = Vec::new();
        if let Ok(buckets) = &picked {
            for bucket in buckets {
                let current = open.iter().find(|alert| alert.key() == bucket.id());
                let mut alert = current.map_or_else(
                    || Alert::new(make_id(), self.origin(trigger), self.now),
                    |alert| (*alert).clone(),
                );
                alert.agg_alert_content = Some(bucket.content(&selector.parent));
                groups.push(if current.is_some() {
                    Category::Deduped
                } else {
                    Category::New
                });
                alerts.push(alert);
            }
            let is_gone =
                |alert: &&&Alert| !buckets.iter().any(|bucket| bucket.id() == alert.key());
            for alert in open.iter().filter(is_gone) {
                let mut alert = (*alert).clone();
                alert.ends(State::Completed, self.now);
                groups.push(Category::Completed);
                alerts.push(alert);
            }
        }
        let error = picked.as_ref().err().cloned();
        let mut ctx = self.ctx(trigger, json!({}));
        if let Some(error) = &error {
            ctx["error"] = json!(error);
        }
        let mut model = Model {
            value: json!({"ctx": ctx}),
            about: None,
        };
        let mut messages = Vec::new();
        for action in &trigger.actions {
            let (about, model) = ((alerts.as_slice(), groups.as_slice()), &mut model);
            messages.extend(self.about(action, about, error.is_some(), model, room));
        }
        Outcome {
            id: trigger.id.clone(),
            name: trigger.name.clone(),
            fired: !alerts.is_empty(),
            error,
            buckets: Some((selector.parent.clone(), picked.unwrap_or_default())),
            alerts,
            messages,
        }
    }

    /// The messages of `action` about `alerts`, which are in `groups`: one for all or one for each. Those that somebody
    /// takes care of are left out.
    fn about(
        &self,
        action: &Action,
        (alerts, groups): (&[Alert], &[Category]),
        failed: bool,
        model: &mut Model,
        room: &Room,
    ) -> Vec<Message> {
        let loud: Vec<usize> = (0..alerts.len())
            .filter(|at| alerts[*at].state != State::Acknowledged)
            .collect();
        let mut message_about = |about: Vec<usize>| {
            model.turn_to(&about, alerts, groups);
            let waits = |at: &usize| action.waits(alerts[*at].told(&action.id), self.now);
            let waits = !about.is_empty() && about.iter().all(waits);
            self.message(action, &model.value, about, waits, room)
        };
        let default = Policy::PerAlert(vec![Category::Deduped, Category::New]);
        match action.policy.as_ref().unwrap_or(&default) {
            _ if failed => vec![message_about(loud)],
            Policy::PerAlert(wanted) if alerts.len() <= MAX_MESSAGES => loud
                .into_iter()
                .filter(|at| wanted.contains(&groups[*at]))
                .map(|at| message_about(vec![at]))
                .collect(),
            _ if loud.is_empty() => Vec::new(),
            _ => vec![message_about(loud)],
        }
    }

    /// The message of `action` that `model` makes. One that is too long is not sent.
    fn message(
        &self,
        action: &Action,
        model: &Value,
        about: Vec<usize>,
        waits: bool,
        room: &Room,
    ) -> Message {
        let subject = action.subject.as_ref();
        let subject = subject.map(|template| room.render(template, model));
        let written = subject
            .transpose()
            .and_then(|subject| Ok((subject, room.render(&action.message, model)?)));
        let fate = match &written {
            _ if waits => Fate::Waits,
            Ok(_) => Fate::Ready,
            Err(why) => Fate::Failed(self.now, why.clone()),
        };
        let (subject, text) = written.unwrap_or_default();
        Message {
            action: action.id.clone(),
            name: action.name.clone(),
            channel: action.channel.clone(),
            subject,
            text,
            about,
            fate,
        }
    }

    /// The answer of `_execute` to a run with these `outcomes`.
    #[must_use]
    pub fn answer(&self, outcomes: &[Outcome]) -> Value {
        let mut results: Vec<Value> = self.result.iter().cloned().collect();
        let mut triggers = Map::new();
        let mut room = ROOM;
        for outcome in outcomes {
            if let (Some((parent, buckets)), Some(result)) = (&outcome.buckets, results.first_mut())
            {
                let picked: Vec<usize> = buckets.iter().map(|bucket| bucket.index).collect();
                result["aggregations"][&outcome.id] =
                    json!({"parent_bucket_path": parent, "bucket_indices": picked});
            }
            triggers.insert(outcome.id.clone(), outcome.render(&mut room));
        }
        json!({
            "monitor_name": self.monitor.name,
            "period_start": self.start,
            "period_end": self.end,
            "error": null,
            "input_results": {
                "results": results,
                "ppl_query_results": [],
                "ppl_num_results": null,
                "error": self.result.as_ref().err(),
            },
            "trigger_results": triggers,
        })
    }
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

    fn render(&self, room: &mut usize) -> Value {
        let Some((parent, buckets)) = &self.buckets else {
            let actions: Map<String, Value> = self
                .messages
                .iter()
                .map(|message| (message.action.clone(), message.render(room)))
                .collect();
            return json!({
                "name": self.name,
                "triggered": self.fired,
                "action_results": actions,
                "ppl_query_results": [],
                "error": self.error,
            });
        };
        let picked: Map<String, Value> = buckets
            .iter()
            .map(|bucket| {
                (
                    bucket.id(),
                    json!({"agg_alert_content": bucket.content(parent)}),
                )
            })
            .collect();
        let mut actions = json!({});
        for message in &self.messages {
            for about in &message.about {
                actions[self.alerts[*about].key()][&message.action] = message.render(room);
            }
        }
        json!({
            "name": self.name,
            "agg_result_buckets": picked,
            "action_results": actions,
            "error": self.error,
        })
    }
}

#[cfg(test)]
mod tests;
