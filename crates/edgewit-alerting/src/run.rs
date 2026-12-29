//! One run of a monitor, between its search and its messages: which triggers fire, what the messages say, and what the
//! alerts become.

mod chained;
mod documents;
mod message;
mod outcome;

use std::cell::Cell;

use edgewit_core::aggs::script::{Condition as Script, Failure};
use serde_json::{Map, Value, json};

pub use chained::{Chain, Ran};
pub use documents::{Seen, by_query, most_documents};
pub use message::{Fate, Message};
pub use outcome::Outcome;

use crate::{
    action::{Action, Category, Policy},
    alert::{Alert, Origin, State},
    buckets::Selector,
    limits,
    monitor::{Input, Kind, Monitor},
    ppl::{Answers, Condition},
    template::{LONGEST, Template},
    time,
    trigger::{Trigger, When},
};
use outcome::Picked;

/// The most alerts that a monitor has at once.
pub const MAX_ALERTS: usize = 10_000;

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
    /// What the queries of a monitor found that asks with PPL.
    pub ppl: Answers,
    /// The name of this cluster, for a cluster metrics monitor that may look at others.
    pub cluster: Option<&'a str>,
    pub now: i64,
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

    /// The message of `action` that `model` makes. One that is too long is not sent.
    fn message(
        &self,
        action: &Action,
        model: &Value,
        about: Vec<usize>,
        waits: bool,
        now: i64,
    ) -> Message {
        let subject = action.subject.as_ref();
        let subject = subject.map(|template| self.render(template, model));
        let written = subject
            .transpose()
            .and_then(|subject| Ok((subject, self.render(&action.message, model)?)));
        let fate = match &written {
            _ if waits => Fate::Waits,
            Ok(_) => Fate::Ready,
            Err(why) => Fate::Failed(now, why.clone()),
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
            .filter_map(|trigger| {
                let of_trigger =
                    |alert: &&Alert| alert.trigger_id == trigger.id && !alert.is_over();
                let open: Vec<&Alert> = open.iter().filter(of_trigger).collect();
                match &trigger.when {
                    When::Results { condition, source } => {
                        let current = open.first().copied();
                        let alert = json!({"alert": current.map(Alert::model)});
                        let model = json!({"ctx": self.ctx(trigger, alert)});
                        let (holds, clusters) = self.holds(condition, &model["ctx"]);
                        let holds =
                            holds.map_err(|failure| format!("{source}\n{}", failure.cause().1));
                        let mut outcome =
                            self.whole(trigger, &model, holds, current, (make_id, &room));
                        if let Some(clusters) = clusters {
                            for alert in outcome.alerts.iter_mut().filter(|alert| !alert.is_over())
                            {
                                alert.clusters.clone_from(&clusters);
                            }
                            outcome.picked = Picked::Clusters(clusters);
                        }
                        Some(outcome)
                    }
                    When::Buckets(selector) => {
                        Some(self.by_bucket(trigger, selector, &open, (make_id, &room)))
                    }
                    When::Ppl(condition) => {
                        let current = open.first().copied();
                        let (holds, rows) = self.ppl.judge(&trigger.id, condition);
                        let model = json!({"ctx": self.ctx(trigger, json!({
                            "alert": current.map(Alert::model),
                            "results": [],
                            "ppl_query_results": rows,
                            "error": holds.as_ref().err(),
                        }))});
                        let picked = Picked::Rows(match condition {
                            Condition::Custom(_) => rows.to_vec(),
                            Condition::Count { .. } => Vec::new(),
                        });
                        let outcome = self.whole(trigger, &model, holds, current, (make_id, &room));
                        Some(self.about_rows(Outcome { picked, ..outcome }, rows))
                    }
                    When::Documents { .. } | When::Monitors { .. } => None,
                }
            })
            .collect()
    }

    /// The model of conditions and messages, with `more` in `ctx`.
    fn ctx(&self, trigger: &Trigger, more: Value) -> Value {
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

    /// Whether `condition` holds for `ctx`, and in which clusters. One about several is asked about each alone.
    fn holds(
        &self,
        condition: &Script,
        ctx: &Value,
    ) -> (Result<bool, Failure>, Option<Vec<String>>) {
        let input = self.monitor.input.as_ref();
        let (Some(Input::Api(metrics)), Some(local)) = (input, self.cluster) else {
            return (condition.holds(ctx), None);
        };
        if !metrics.asks_others(local) {
            let holds = condition.holds(ctx);
            let fired = (holds == Ok(true)).then(|| local.to_owned());
            return (holds, Some(fired.into_iter().collect()));
        }
        let answers = self.result.as_ref().ok().and_then(Value::as_object);
        let mut fired = Vec::new();
        for (cluster, answer) in answers.into_iter().flatten() {
            let mut ctx = ctx.clone();
            ctx["results"] = json!([{cluster: answer}]);
            match condition.holds(&ctx) {
                Ok(true) => fired.push(cluster.clone()),
                Ok(false) => {}
                Err(failure) => return (Err(failure), Some(Vec::new())),
            }
        }
        (Ok(!fired.is_empty()), Some(fired))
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
            room.message(action, model, vec![0], waits, self.now)
        });
        Outcome {
            id: trigger.id.clone(),
            name: trigger.name.clone(),
            fired,
            error: holds.err(),
            picked: Picked::Whole,
            messages: messages.collect(),
            alerts,
        }
    }

    /// Notes in the alert of `outcome` which `rows` of the monitor's query it is about, unless somebody takes care of it.
    fn about_rows(&self, mut outcome: Outcome, rows: &[Value]) -> Outcome {
        let query = match &self.monitor.input {
            Some(Input::Ppl { query }) => Some(query.clone()),
            _ => None,
        };
        let is_open = |alert: &&mut Alert| matches!(alert.state, State::Active | State::Error);
        for alert in outcome.alerts.iter_mut().filter(is_open) {
            alert.query.clone_from(&query);
            alert.query_results = rows.to_vec();
        }
        outcome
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
            picked: Picked::Buckets(selector.parent.clone(), picked.unwrap_or_default()),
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
            room.message(action, &model.value, about, waits, self.now)
        };
        let default = Policy::PerAlert(vec![Category::Deduped, Category::New]);
        match action.policy.as_ref().unwrap_or(&default) {
            _ if failed => vec![message_about(loud)],
            Policy::PerAlert(wanted) if alerts.len() <= limits::get().messages => loud
                .into_iter()
                .filter(|at| wanted.contains(&groups[*at]))
                .map(|at| message_about(vec![at]))
                .collect(),
            _ if loud.is_empty() => Vec::new(),
            _ => vec![message_about(loud)],
        }
    }

    /// The answer of `_execute` to a run with these `outcomes`.
    #[must_use]
    pub fn answer(&self, outcomes: &[Outcome]) -> Value {
        let is_ppl = self.monitor.kind == Kind::Ppl;
        let results = self.result.iter().filter(|_| !is_ppl);
        let mut results: Vec<Value> = results.cloned().collect();
        let rows = self.ppl.all.as_ref();
        let mut triggers = Map::new();
        let mut room = ROOM;
        for outcome in outcomes {
            if let (Picked::Buckets(parent, buckets), Some(result)) =
                (&outcome.picked, results.first_mut())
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
            "error": self.result.as_ref().err().filter(|_| self.monitor.kind == Kind::Document),
            "input_results": {
                "results": results,
                "ppl_query_results": rows.map_or(&[][..], |all| &all.rows),
                "ppl_num_results": rows.map(|all| all.count),
                "error": self.result.as_ref().err(),
            },
            "trigger_results": triggers,
        })
    }
}

#[cfg(test)]
mod tests;
