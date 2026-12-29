//! The runs of monitors: the job that runs each when it is due, on a single node or on the cluster manager, and one
//! run, from the search to the messages.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};

use axum::{Router, http::Method};
use edgewit_alerting::{
    alert::Alert,
    limits,
    monitor::{Input, Kind, Monitor, body},
    run::{Fate, Found, Outcome},
    workflow::Workflow,
};
use edgewit_core::{engine::Engine, id, units};
use edgewit_notifications::{event, message::Message};
use edgewit_security::user::User;
use edgewit_sigma::rule::Rule;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::{
    comments,
    kept::{self, Lines, OF_DETECTORS, OF_MONITORS, Shelf, histories::Tidier},
    store::{self, Stored, StoredRule},
    workflows::run::{Part, Place},
};
use crate::{
    cluster::Cluster,
    forward::run::Source,
    indices::blocking,
    internal::{Failed, as_user, send_with},
    node::Node,
    security::audit::now_millis,
    security_analytics::watch::Watch,
    sm_jobs::encode,
};

/// How often the job looks for monitors that are due. Schedules have seconds as their smallest unit.
const EVERY: Duration = Duration::from_secs(1);

/// How often alerts that nothing belongs to any more are looked for, when no monitor changed.
const TIDY: i64 = 60 * 60 * 1000;

/// How many monitors run at once.
const AT_ONCE: usize = 4;

/// Why a run failed whose search took longer than `patience`.
pub(super) fn late(patience: Duration) -> String {
    let patience = i64::try_from(patience.as_millis()).unwrap_or(i64::MAX);
    format!("no answer within {}", units::time_text(patience))
}

/// The most buckets of a composite aggregation that a run looks at.
const MAX_BUCKETS: usize = 10_000;

/// Starts the job, which works through `api`: that of the whole cluster, without sign-in.
pub fn start(source: Source, api: Router) {
    let api = Arc::new(api);
    let _ = source.node.alerting.api.set(Arc::downgrade(&api));
    tokio::spawn(job(source, api));
}

/// When a monitor or a workflow is due, as long as it stays the same.
struct Due {
    /// The sequence number of the change that made it.
    seq_no: u64,
    job: Job,
    at: Option<i64>,
}

/// The rules of detectors by their ids.
type Rules = BTreeMap<String, StoredRule>;

/// What the job runs.
#[derive(Clone)]
enum Job {
    Monitor(Arc<Monitor>),
    Workflow(Arc<Workflow>),
    Detector(Arc<Watch>),
}

impl Job {
    /// The job that is `stored`; `rules` are those of all detectors.
    fn read(stored: &Stored, rules: &Rules) -> Result<Self, String> {
        if stored.monitor["type"] == "detector" {
            let watch = Watch::read(&stored.monitor, rules);
            let watch = watch.map_err(|refusal| refusal.reason)?;
            return Ok(Self::Detector(Arc::new(watch)));
        }
        if stored.monitor["type"] == "workflow" {
            let workflow = Workflow::read(&stored.monitor);
            let workflow = workflow.map_err(|refused| format!("{refused:?}"))?;
            return Ok(Self::Workflow(Arc::new(workflow)));
        }
        let monitor = Monitor::read(&stored.monitor).map_err(|refusal| refusal.reason)?;
        Ok(Self::Monitor(Arc::new(monitor)))
    }

    /// When it runs next after `now`; `None` while it is off.
    fn next(&self, now: i64) -> Option<i64> {
        let (enabled, schedule) = match self {
            Self::Monitor(monitor) => (monitor.enabled, &monitor.schedule),
            Self::Workflow(workflow) => (workflow.enabled, &workflow.schedule),
            Self::Detector(watch) => (watch.monitor.enabled, &watch.monitor.schedule),
        };
        schedule.next(enabled?, now)
    }
}

async fn job(source: Source, api: Arc<Router>) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let slots = Arc::new(Semaphore::new(AT_ONCE));
    let mut due: HashMap<String, Due> = HashMap::new();
    // The change of the monitors and the time when the alerts were last tidied.
    let mut tidied: Option<(u64, i64)> = None;
    let mut histories = Tidier::default();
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
            match kept::tidy(&api, &source.engine, &stored, now).await {
                Ok(()) => tidied = Some((stored.next, now)),
                Err(failed) => tracing::warn!("alerting: cannot tidy up: {}", failed.reason),
            }
        }
        histories.tidy(&api, &source.engine, now).await;
        let rules = stored.rules;
        let mut jobs = stored.monitors;
        jobs.extend(stored.workflows);
        jobs.extend(stored.detectors);
        due.retain(|id, _| jobs.contains_key(id));
        for (id, stored) in jobs {
            let Some((job, end)) = is_due(&mut due, &id, (&stored, &rules), now) else {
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
                let cluster = source.cluster.as_ref().map(|context| &context.cluster);
                let on = On {
                    node: &source.node,
                    engine: &source.engine,
                    cluster: cluster.map(AsRef::as_ref),
                    api: &api,
                    user: stored.user.as_ref(),
                    is_dry: false,
                    shelf: match job {
                        Job::Detector(_) => &OF_DETECTORS,
                        Job::Monitor(_) | Job::Workflow(_) => &OF_MONITORS,
                    },
                };
                let id = (id.as_str(), stored.version);
                let ran = match &job {
                    Job::Monitor(monitor) => on.monitor(Some(id), monitor).at(end).await,
                    Job::Workflow(workflow) => on.workflow(id, workflow).at(end).await,
                    Job::Detector(watch) => on.detector(id, watch).at(end).await,
                };
                if let Err(failed) = ran {
                    tracing::warn!("alerting: [{}] did not run: {}", id.0, failed.reason);
                }
            });
        }
    }
}

/// The monitor or workflow `id`, and the time of its run, when that has come.
fn is_due(
    due: &mut HashMap<String, Due>,
    id: &str,
    (stored, rules): (&Stored, &Rules),
    now: i64,
) -> Option<(Job, i64)> {
    if due.get(id).is_none_or(|due| due.seq_no != stored.seq_no) {
        let job = match Job::read(stored, rules) {
            Ok(job) => job,
            Err(reason) => {
                tracing::warn!("alerting: cannot use [{id}]: {reason}");
                return None;
            }
        };
        let new = Due {
            seq_no: stored.seq_no,
            at: job.next(now),
            job,
        };
        due.insert(id.to_owned(), new);
    }
    let due = due.get_mut(id)?;
    let at = due.at.filter(|at| *at <= now)?;
    due.at = due.job.next(now);
    Some((due.job.clone(), at))
}

/// Where and how something runs.
#[derive(Clone, Copy)]
pub(crate) struct On<'a> {
    pub node: &'a Node,
    pub engine: &'a Engine,
    pub cluster: Option<&'a Cluster>,
    pub api: &'a Router,
    /// Who it searches as when security is on.
    pub user: Option<&'a User>,
    /// Whether nothing is sent or kept.
    pub is_dry: bool,
    /// Where the alerts and findings are kept.
    pub shelf: &'static Shelf,
}

impl<'a> On<'a> {
    /// A run of `monitor`. The `id` and version are those of one that is stored; its alerts are kept.
    pub(super) fn monitor(self, id: Option<(&'a str, u64)>, monitor: &'a Monitor) -> Run<'a> {
        Run {
            on: self,
            id,
            monitor,
            part: None,
            rules: None,
        }
    }

    /// A run of a detector, by its id and version.
    fn detector(self, id: (&'a str, u64), watch: &'a Watch) -> Run<'a> {
        Run {
            rules: Some(&watch.rules),
            ..self.monitor(Some(id), &watch.monitor)
        }
    }
}

/// One run of a monitor.
pub(super) struct Run<'a> {
    pub on: On<'a>,
    pub id: Option<(&'a str, u64)>,
    pub monitor: &'a Monitor,
    /// The run of a workflow that this is a part of.
    pub part: Option<Part<'a>>,
    /// What documents are held against instead of the queries of the monitor, in their order.
    pub rules: Option<&'a [Rule]>,
}

/// What came of a run.
pub(super) struct Came {
    /// What `_execute` answers.
    pub answer: Value,
    /// The ids of the alerts that a workflow asks about.
    pub alerts: Vec<String>,
    /// The documents that a document-level monitor found, each as its index and its id.
    pub found: Vec<Place>,
}

impl Run<'_> {
    /// Runs it for the time that ends at `end`, and answers what `_execute` does.
    ///
    /// # Errors
    ///
    /// Its alerts cannot be read or kept. A search that fails makes an alert instead.
    pub async fn at(&self, end: i64) -> Result<Value, Failed> {
        self.come(end).await.map(|came| came.answer)
    }

    /// Runs it as [`Self::at`] does, with what a workflow needs to know.
    pub(super) async fn come(&self, end: i64) -> Result<Came, Failed> {
        if let Some(Input::Documents(input)) = &self.monitor.input {
            return self.over_documents(input, end).await;
        }
        let mut open = match self.id {
            Some((id, _)) if self.audit().is_none() => kept::open(self.on.api, id).await?,
            _ => Vec::new(),
        };
        let mut triggers = self.monitor.triggers.iter();
        if triggers.any(|trigger| !trigger.actions.is_empty()) {
            let settings = &self.on.node.settings;
            comments::add(self.on.api, settings, &mut open).await?;
        }
        let start = self.monitor.schedule.start_of(end);
        let (id, version) = self.id.unwrap_or_default();
        let execution = self.execution(end)?;
        let (result, ppl) = self.results(start, end).await;
        let found = Found {
            monitor: self.monitor,
            id,
            version,
            execution: &execution,
            start,
            end,
            result,
            ppl,
            cluster: limits::get()
                .clusters
                .then_some(self.on.node.cluster_name.as_str()),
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
        if let Some(part) = self.audit() {
            let alerts = self.note(part, &mut outcomes, Lines::default(), found.now);
            return Ok(Came {
                alerts: alerts.await?,
                answer: found.answer(&outcomes),
                found: Vec::new(),
            });
        }
        for outcome in &mut outcomes {
            self.on.tell(outcome).await;
            outcome.settle();
        }
        if let Some((id, _)) = self.id.filter(|_| !self.on.is_dry) {
            let mut alerts: Vec<Alert> = outcomes
                .iter()
                .flat_map(|outcome| outcome.alerts.iter().cloned())
                .collect();
            alerts.extend(kept::without_trigger(
                &open,
                &self.monitor.triggers,
                found.now,
            ));
            // First, so that who sees the alerts also sees that it ran.
            self.on.node.alerting.has_run(id, found.now);
            let (api, engine) = (self.on.api, self.on.engine);
            kept::save(api, engine, self.on.shelf, (&open, &alerts), found.now).await?;
        }
        Ok(Came {
            answer: found.answer(&outcomes),
            alerts: Vec::new(),
            found: Vec::new(),
        })
    }

    /// What the monitor looks at, for the time from `start` to `end`.
    pub(super) async fn look(&self, start: i64, end: i64) -> Result<Value, Failed> {
        match &self.monitor.input {
            // Not here: [`Self::over_documents`] and [`Self::results`].
            None | Some(Input::Documents(_) | Input::Ppl { .. }) => Ok(Value::Null),
            Some(Input::Api(metrics)) => self.look_at(metrics).await,
            Some(Input::Search {
                indices, template, ..
            }) => {
                let indices: Vec<String> = indices.iter().map(|index| encode(index)).collect();
                let path = format!("/{}/_search", indices.join(","));
                let mut body = body(template, start, end).map_err(Failed::without_answer)?;
                if let Some(only) = self.only() {
                    let query = body["query"].take();
                    let query = Some(query).filter(|query| !query.is_null());
                    let query = query.unwrap_or_else(|| json!({"match_all": {}}));
                    body["query"] = json!({"bool": {"must": query, "filter": only}});
                }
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
    pub(super) async fn ask(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Failed> {
        let (api, extensions) = as_user(self.on.node, self.on.api, self.on.user, "monitor")?;
        send_with(api, method, path, body, extensions).await
    }
}

impl On<'_> {
    /// Sends the messages of `outcome` that do not wait.
    pub(super) async fn tell(&self, outcome: &mut Outcome) {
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
                match delivery.answer(&event::Source::new(sent.title, message.channel.clone())) {
                    Ok(answer) => Fate::Sent(at, Some(answer.to_string())),
                    Err(refusal) => Fate::Failed(at, refusal.reason),
                }
            };
        }
    }
}

pub(super) fn new_id() -> Result<String, Failed> {
    id::generate().map_err(Failed::without_answer)
}

#[cfg(test)]
mod tests;
