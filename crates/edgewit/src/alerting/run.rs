//! The runs of monitors: the job that runs each when it is due, on a single node or on the cluster manager, and one
//! run, from the search to the messages.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    Router,
    http::{Extensions, Method},
};
use edgewit_alerting::{
    alert::{Alert, State},
    monitor::{Input, Kind, Monitor, body},
    run::{Fate, Found, Outcome},
};
use edgewit_core::{engine::Engine, id};
use edgewit_notifications::message::Message;
use edgewit_security::user::User;
use serde_json::{Value, json};
use tokio::{sync::Semaphore, time::timeout};

use super::{
    kept,
    store::{self, Stored},
};
use crate::{
    forward::run::Source,
    indices::blocking,
    internal::{Failed, send_with},
    node::Node,
    security::{self, RunAs, audit::now_millis},
    sm_jobs::encode,
};

/// How often the job looks for monitors that are due. Schedules have seconds as their smallest unit.
const EVERY: Duration = Duration::from_secs(1);

/// How often alerts that nothing belongs to any more are looked for, when no monitor changed.
const TIDY: i64 = 60 * 60 * 1000;

/// How many monitors run at once.
const AT_ONCE: usize = 4;

/// How long the search of a monitor may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// The most buckets of a composite aggregation that a run looks at.
const MAX_BUCKETS: usize = 10_000;

/// Starts the job, which works through `api`: that of the whole cluster, without sign-in.
pub fn start(source: Source, api: Router) {
    let api = Arc::new(api);
    let _ = source.node.alerting.api.set(Arc::downgrade(&api));
    tokio::spawn(job(source, api));
}

/// When a monitor is due, as long as it stays the same.
struct Due {
    version: u64,
    monitor: Arc<Monitor>,
    at: Option<i64>,
}

async fn job(source: Source, api: Arc<Router>) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let slots = Arc::new(Semaphore::new(AT_ONCE));
    let mut due: HashMap<String, Due> = HashMap::new();
    // The change of the monitors and the time when the alerts were last tidied.
    let mut tidied: Option<(u64, i64)> = None;
    loop {
        every.tick().await;
        if !source.active() {
            due.clear();
            tidied = None;
            continue;
        }
        let data = source.node.data_dir.clone();
        let Ok(stored) = blocking(move || Ok(store::load(&data)?)).await else {
            tracing::warn!("alerting: cannot read {}", store::FILE);
            continue;
        };
        let now = now_millis();
        let is_tidy = tidied.is_some_and(|(next, at)| next == stored.next && now < at + TIDY);
        if !is_tidy && stored.next > 0 {
            source.node.alerting.forget(&stored);
            let known: Vec<&String> = stored.monitors.keys().collect();
            match kept::tidy(&api, &source.engine, &known, now).await {
                Ok(()) => tidied = Some((stored.next, now)),
                Err(failed) => tracing::warn!("alerting: cannot tidy up: {}", failed.reason),
            }
        }
        due.retain(|id, _| stored.monitors.contains_key(id));
        for (id, stored) in stored.monitors {
            let Some((monitor, end)) = is_due(&mut due, &id, &stored, now) else {
                continue;
            };
            let (source, api, slots) = (source.clone(), Arc::clone(&api), Arc::clone(&slots));
            tokio::spawn(async move {
                let Ok(_slot) = slots.acquire().await else {
                    return;
                };
                let busy = source.node.alerting.busy(&id);
                // The run before takes longer than its period: this one is left out.
                let Ok(_busy) = busy.try_lock() else {
                    return;
                };
                let run = Run {
                    node: &source.node,
                    engine: &source.engine,
                    api: &api,
                    id: Some((&id, stored.version)),
                    monitor: &monitor,
                    user: stored.user.as_ref(),
                    is_dry: false,
                };
                if let Err(failed) = run.at(end).await {
                    tracing::warn!(
                        "alerting: the monitor [{id}] did not run: {}",
                        failed.reason
                    );
                }
            });
        }
    }
}

/// The monitor `id`, and the time of its run, when that has come.
fn is_due(
    due: &mut HashMap<String, Due>,
    id: &str,
    stored: &Stored,
    now: i64,
) -> Option<(Arc<Monitor>, i64)> {
    if due.get(id).is_none_or(|due| due.version != stored.version) {
        let monitor = match Monitor::read(&stored.monitor) {
            Ok(monitor) => Arc::new(monitor),
            Err(refusal) => {
                tracing::warn!(
                    "alerting: cannot use the monitor [{id}]: {}",
                    refusal.reason
                );
                return None;
            }
        };
        let since = monitor.enabled;
        let new = Due {
            version: stored.version,
            at: since.and_then(|since| monitor.schedule.next(since, now)),
            monitor,
        };
        due.insert(id.to_owned(), new);
    }
    let due = due.get_mut(id)?;
    let at = due.at.filter(|at| *at <= now)?;
    due.at = due
        .monitor
        .enabled
        .and_then(|since| due.monitor.schedule.next(since, now));
    Some((Arc::clone(&due.monitor), at))
}

/// One run of a monitor.
pub(super) struct Run<'a> {
    pub node: &'a Node,
    pub engine: &'a Engine,
    pub api: &'a Router,
    /// The id and version of a monitor that is stored; its alerts are kept.
    pub id: Option<(&'a str, u64)>,
    pub monitor: &'a Monitor,
    /// Who it searches as when security is on.
    pub user: Option<&'a User>,
    /// Whether nothing is sent or kept.
    pub is_dry: bool,
}

impl Run<'_> {
    /// Runs it for the time that ends at `end`, and answers what `_execute` does.
    ///
    /// # Errors
    ///
    /// Its alerts cannot be read or kept. A search that fails makes an alert instead.
    pub async fn at(&self, end: i64) -> Result<Value, Failed> {
        let open = match self.id {
            Some((id, _)) => kept::open(self.api, id).await?,
            None => Vec::new(),
        };
        let start = self.monitor.schedule.start_of(end);
        let (id, version) = self.id.unwrap_or_default();
        let execution = format!("{id}_{end}_{}", new_id()?);
        let result = match timeout(PATIENCE, self.look(start, end)).await {
            Ok(found) => found.map_err(|failed| failed.reason),
            Err(_) => Err(format!("no answer within {} seconds", PATIENCE.as_secs())),
        };
        let found = Found {
            monitor: self.monitor,
            id,
            version,
            execution: &execution,
            start,
            end,
            result,
            now: now_millis(),
        };
        let mut without_id = None;
        let mut outcomes = found.judge(&open, &mut || {
            new_id().unwrap_or_else(|failed| {
                without_id = Some(failed);
                String::new()
            })
        });
        if let Some(failed) = without_id {
            return Err(failed);
        }
        for outcome in &mut outcomes {
            self.tell(outcome).await;
            outcome.settle();
        }
        if let Some((id, _)) = self.id.filter(|_| !self.is_dry) {
            let mut alerts: Vec<Alert> = outcomes
                .iter()
                .flat_map(|outcome| outcome.alerts.iter().cloned())
                .collect();
            alerts.extend(self.without_trigger(&open, found.now));
            // First, so that who sees the alerts also sees that it ran.
            self.node.alerting.has_run(id, found.now);
            kept::save(self.api, self.engine, (&open, &alerts), found.now).await?;
        }
        Ok(found.answer(&outcomes))
    }

    /// The alerts of `open` whose trigger is no longer in the monitor: they end.
    fn without_trigger(&self, open: &[Alert], now: i64) -> Vec<Alert> {
        let triggers = &self.monitor.triggers;
        let is_gone = |alert: &&Alert| !triggers.iter().any(|one| one.id == alert.trigger_id);
        let mut gone: Vec<Alert> = open.iter().filter(is_gone).cloned().collect();
        for alert in &mut gone {
            alert.ends(State::Deleted, now);
        }
        gone
    }

    /// What the monitor looks at, for the time from `start` to `end`.
    async fn look(&self, start: i64, end: i64) -> Result<Value, Failed> {
        match &self.monitor.input {
            None => Ok(Value::Null),
            Some(Input::Api { path, .. }) => self.ask(Method::GET, &format!("/{path}"), None).await,
            Some(Input::Search {
                indices, template, ..
            }) => {
                let indices: Vec<String> = indices.iter().map(|index| encode(index)).collect();
                let path = format!("/{}/_search", indices.join(","));
                let body = body(template, start, end).map_err(Failed::without_answer)?;
                self.search(&path, body).await
            }
        }
    }

    /// The answer to the search `body`, with all buckets of the composite aggregations that triggers look at.
    async fn search(&self, path: &str, mut body: Value) -> Result<Value, Failed> {
        let mut answer = self.ask(Method::POST, path, Some(&body)).await?;
        if self.monitor.kind != Kind::Bucket {
            return Ok(answer);
        }
        let kind = if body.get("aggs").is_some() {
            "aggs"
        } else {
            "aggregations"
        };
        for name in self.monitor.parents() {
            if body[kind][name].get("composite").is_none() {
                continue;
            }
            body["size"] = json!(0);
            loop {
                let after = answer["aggregations"][name]["after_key"].take();
                if after.is_null() {
                    break;
                }
                body[kind][name]["composite"]["after"] = after;
                let mut page = self.ask(Method::POST, path, Some(&body)).await?;
                let page = page["aggregations"][name].take();
                let found = &mut answer["aggregations"][name];
                found["after_key"] = page["after_key"].clone();
                let (Some(all), Value::Array(more)) =
                    (found["buckets"].as_array_mut(), page["buckets"].clone())
                else {
                    break;
                };
                all.extend(more);
                if all.len() > MAX_BUCKETS {
                    return Err(Failed::without_answer(format!(
                        "[{name}] has more than {MAX_BUCKETS} buckets"
                    )));
                }
            }
        }
        Ok(answer)
    }

    /// Sends a request to the API with the permissions of the monitor's user.
    async fn ask(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, Failed> {
        let mut extensions = Extensions::new();
        let forwarder = &self.node.forwarder;
        let mut api = self.api.clone();
        if forwarder.secured {
            let layer = forwarder.security.get();
            let layer = layer.ok_or_else(|| Failed::without_answer("security is not ready"))?;
            let user = self.user.cloned().ok_or_else(|| {
                Failed::without_answer(
                    "the monitor was written while security was off: write it again",
                )
            })?;
            let subject = layer.security.subject(&layer.security.config(), user, None);
            extensions.insert(RunAs(Arc::new(subject)));
            api = security::protect(api, Arc::clone(layer));
        }
        send_with(api, method, path, body, extensions).await
    }

    /// Sends the messages of `outcome` that do not wait.
    async fn tell(&self, outcome: &mut Outcome) {
        let is_ready = |fate: &Fate| *fate == Fate::Ready;
        if !outcome
            .messages
            .iter()
            .any(|message| is_ready(&message.fate))
        {
            return;
        }
        let data = self.node.data_dir.clone();
        let load = move || Ok(crate::notifications::store::load(&data)?);
        let channels = blocking(load).await.unwrap_or_default();
        for message in &mut outcome.messages {
            if !is_ready(&message.fate) {
                continue;
            }
            let at = now_millis();
            message.fate = if self.is_dry {
                Fate::Sent(at, None)
            } else if message.text.is_empty() {
                Fate::Failed(
                    at,
                    format!(
                        "Message content missing in the Destination with id: {}",
                        message.channel
                    ),
                )
            } else if channels.get(&message.channel).is_none() {
                Fate::Failed(
                    at,
                    format!(
                        "Unable to find a Notification Channel or Destination config with id [{}]",
                        message.channel
                    ),
                )
            } else {
                let sent = Message {
                    title: message.title().to_owned(),
                    text: message.text.clone(),
                };
                let notifier = &self.node.notifier;
                let delivery = notifier.deliver(&channels, &message.channel, &sent).await;
                match delivery.answer(&sent.title) {
                    Ok(answer) => Fate::Sent(at, Some(answer.to_string())),
                    Err(refusal) => Fate::Failed(at, refusal.reason),
                }
            };
        }
    }
}

fn new_id() -> Result<String, Failed> {
    id::generate().map_err(Failed::without_answer)
}

#[cfg(test)]
mod tests;
