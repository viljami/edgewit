//! One run of a monitor, between its search and its messages: which triggers fire, what the messages say, and what the
//! alerts become.

use edgewit_core::date_render;
use serde_json::{Map, Value, json};

use crate::{
    action::{Action, Category, Policy},
    alert::{Alert, Origin, State},
    buckets::{Bucket, Selector},
    monitor::Monitor,
    template::Template,
    trigger::{Trigger, When},
};

/// The subject of a message without one.
const TITLE: &str = "Alerting-Notification Action";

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

    /// As the answer shows it.
    fn render(&self) -> Value {
        let mut output = json!({});
        let (at, error) = match &self.fate {
            Fate::Ready | Fate::Waits => (None, None),
            Fate::Sent(at, answer) => {
                output =
                    json!({"subject": self.subject.as_deref().unwrap_or(""), "message": self.text});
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

impl Found<'_> {
    /// What each trigger says to the result. `open` are the monitor's alerts that are not over; `make_id` names new
    /// ones.
    #[must_use]
    pub fn judge(&self, open: &[Alert], make_id: &mut dyn FnMut() -> String) -> Vec<Outcome> {
        let triggers = self.monitor.triggers.iter();
        triggers
            .map(|trigger| {
                let of_trigger =
                    |alert: &&Alert| alert.trigger_id == trigger.id && !alert.is_over();
                let open: Vec<&Alert> = open.iter().filter(of_trigger).collect();
                match &trigger.when {
                    When::Results { condition, source } => {
                        let current = open.first().copied();
                        let ctx = self.ctx(trigger, json!({"alert": current.map(Alert::model)}));
                        let holds = condition
                            .holds(&ctx)
                            .map_err(|failure| format!("{source}\n{}", failure.cause().1));
                        self.whole(trigger, &ctx, holds, current, make_id)
                    }
                    When::Buckets(selector) => self.by_bucket(trigger, selector, &open, make_id),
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
        ctx: &Value,
        holds: Result<bool, String>,
        current: Option<&Alert>,
        make_id: &mut dyn FnMut() -> String,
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
            message(action, &json!({"ctx": ctx}), vec![0], waits)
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
        make_id: &mut dyn FnMut() -> String,
    ) -> Outcome {
        let picked = self
            .result
            .clone()
            .and_then(|answer| selector.pick(&answer));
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
        let mut messages = Vec::new();
        for action in &trigger.actions {
            messages.extend(self.about(trigger, action, &alerts, &groups, error.as_deref()));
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
        trigger: &Trigger,
        action: &Action,
        alerts: &[Alert],
        groups: &[Category],
        error: Option<&str>,
    ) -> Vec<Message> {
        let loud: Vec<usize> = (0..alerts.len())
            .filter(|at| alerts[*at].state != State::Acknowledged)
            .collect();
        let message_about = |about: Vec<usize>| {
            let of = |wanted: Category| -> Vec<Value> {
                let mut about = about.clone();
                about.retain(|at| groups[*at] == wanted);
                about.iter().map(|at| alerts[*at].model()).collect()
            };
            let mut ctx = self.ctx(
                trigger,
                json!({
                    "newAlerts": of(Category::New),
                    "dedupedAlerts": of(Category::Deduped),
                    "completedAlerts": of(Category::Completed),
                }),
            );
            if let Some(error) = error {
                ctx["error"] = json!(error);
            }
            let waits = |at: &usize| action.waits(alerts[*at].told(&action.id), self.now);
            let waits = !about.is_empty() && about.iter().all(waits);
            message(action, &json!({"ctx": ctx}), about, waits)
        };
        let default = Policy::PerAlert(vec![Category::Deduped, Category::New]);
        match action.policy.as_ref().unwrap_or(&default) {
            _ if error.is_some() => vec![message_about(loud)],
            Policy::PerExecution if loud.is_empty() => Vec::new(),
            Policy::PerExecution => vec![message_about(loud)],
            Policy::PerAlert(wanted) => loud
                .into_iter()
                .filter(|at| wanted.contains(&groups[*at]))
                .map(|at| message_about(vec![at]))
                .collect(),
        }
    }

    /// The answer of `_execute` to a run with these `outcomes`.
    #[must_use]
    pub fn answer(&self, outcomes: &[Outcome]) -> Value {
        let mut results: Vec<Value> = self.result.iter().cloned().collect();
        let mut triggers = Map::new();
        for outcome in outcomes {
            if let (Some((parent, buckets)), Some(result)) = (&outcome.buckets, results.first_mut())
            {
                let picked: Vec<usize> = buckets.iter().map(|bucket| bucket.index).collect();
                result["aggregations"][&outcome.id] =
                    json!({"parent_bucket_path": parent, "bucket_indices": picked});
            }
            triggers.insert(outcome.id.clone(), outcome.render());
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

    fn render(&self) -> Value {
        let Some((parent, buckets)) = &self.buckets else {
            let actions: Map<String, Value> = self
                .messages
                .iter()
                .map(|message| (message.action.clone(), message.render()))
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
                actions[self.alerts[*about].key()][&message.action] = message.render();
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

fn message(action: &Action, model: &Value, about: Vec<usize>, waits: bool) -> Message {
    let render = |template: &Template| template.render(model);
    Message {
        action: action.id.clone(),
        name: action.name.clone(),
        channel: action.channel.clone(),
        subject: action.subject.as_ref().map(render),
        text: render(&action.message),
        about,
        fate: if waits { Fate::Waits } else { Fate::Ready },
    }
}

#[cfg(test)]
mod tests;
