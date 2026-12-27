//! The forwarding job (ADR 0129): on a single node, or on the cluster manager, it reads the change feed of every index
//! a rule matches, sends the changes to the rule's target and stores how far it came. A page that did not arrive whole
//! is read and sent again; the target keeps the newest version of each document, so that changes nothing.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{Router, http::StatusCode};
use edgewit_core::{
    catalog::IndexMeta,
    changes::{Cursor, MAX_SIZE, Page, Position},
    engine::Engine,
};
use futures_util::future::join_all;

use super::{
    CHANGES, WHAT,
    bulk::{Verdict, batches, retry},
    store::{self, Failure, OnError, Progress, Rule, State},
};
use crate::{
    cluster::route::Context,
    error::OpenSearchError,
    indices::blocking,
    node::Node,
    security::{self, restrictions::Reader},
};

/// How often the rules run.
pub const EVERY: Duration = Duration::from_secs(1);

/// The longest wait before a failed index is tried again.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// How many operations of a shard are sent again after its primary changed: a shard has one batch under way at a time,
/// and no batch has more, so the feed showed at most this many that the new primary may not have.
const REWIND: u64 = 1000;

/// The error of an index whose feed no longer holds what comes next.
pub(super) const EXPIRED: &str = "changes_expired_exception";

/// How many pages of one index are sent before the other indices of its rule get their turn.
const PAGES: usize = 100;

/// Where a job that one node runs for all reads and stores.
#[derive(Clone)]
pub struct Source {
    pub engine: Arc<Engine>,
    pub node: Arc<Node>,
    /// The cluster this node is in, whose manager runs the job.
    pub cluster: Option<Arc<Context>>,
}

/// When a failed index is tried again.
#[derive(Debug, Clone, Copy)]
struct Wait {
    until: Instant,
    last: Duration,
}

/// The waits by rule, its generation and index: a rule the API changed is tried at once.
type Waits = HashMap<(String, u64, String), Wait>;

/// Runs the rules every [`EVERY`] while this node is the one to.
pub async fn run(source: Source) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut waits: HashMap<String, Waits> = HashMap::new();
    loop {
        every.tick().await;
        if !source.active() {
            waits.clear();
            continue;
        }
        let rules = match store::load(&source.node.data_dir) {
            Ok(rules) => rules,
            Err(err) => {
                tracing::warn!("forwarding: cannot read {}: {err}", store::FILE);
                continue;
            }
        };
        waits.retain(|name, _| rules.contains_key(name));
        let runs = rules
            .into_iter()
            .filter(|(_, rule)| !rule.paused)
            .map(|(name, rule)| {
                let mut waits = waits.remove(&name).unwrap_or_default();
                let source = source.clone();
                async move {
                    source.run_rule(&name, rule, &mut waits).await;
                    (name, waits)
                }
            });
        let ran = join_all(runs).await;
        waits.extend(ran);
    }
}

impl Source {
    /// Starts all jobs that one node runs for all, through `api`: that of the whole cluster, without sign-in.
    pub fn start_jobs(self, api: &Router) {
        tokio::spawn(run(self.clone()));
        crate::alerting::run::start(self.clone(), api.clone());
        crate::transforms::job::start(self.clone(), api.clone());
        crate::relevance::job::start(self.clone());
        crate::ml::containers::retention::job::start(self.clone());
        crate::ip2geo::job::start(self.clone());
        crate::detectors::job::start(self, api.clone());
    }

    /// Whether this node runs the job now.
    pub(crate) fn active(&self) -> bool {
        let forwarder = &self.node.forwarder;
        let ready = !forwarder.secured || forwarder.security.get().is_some();
        ready
            && self.engine.is_recovered()
            && self
                .cluster
                .as_ref()
                .is_none_or(|context| context.cluster.is_leader())
    }

    /// Forwards what is new in each index `rule` matches.
    async fn run_rule(&self, name: &str, mut rule: Rule, waits: &mut Waits) {
        // A name without an index yet matches nothing.
        let matched = self
            .engine
            .catalog()
            .resolve(&rule.index)
            .unwrap_or_default();
        if rule.indices.keys().any(|index| !matched.contains(index)) {
            let forgotten =
                |rule: &mut Rule| rule.indices.retain(|index, _| matched.contains(index));
            forgotten(&mut rule);
            self.update(name, rule.generation, forgotten).await;
        }
        for index in &matched {
            let Some(meta) = self.engine.catalog().get(index).filter(|meta| !meta.closed) else {
                continue;
            };
            let mut progress = rule
                .indices
                .get(index)
                .filter(|progress| progress.uuid == meta.uuid)
                .cloned()
                .unwrap_or_else(|| Progress {
                    uuid: meta.uuid.clone(),
                    ..Progress::default()
                });
            let key = (name.to_owned(), rule.generation, index.clone());
            let waiting = waits
                .get(&key)
                .is_some_and(|wait| Instant::now() < wait.until);
            if progress.stopped() || waiting {
                continue;
            }
            for _ in 0..PAGES {
                let before = progress.clone();
                let more = self.step(&rule, &meta, &mut progress).await;
                if progress != before {
                    let now = progress.clone();
                    let known = self
                        .update(name, rule.generation, |rule| {
                            rule.indices.insert(index.clone(), now);
                        })
                        .await;
                    if !known {
                        return;
                    }
                }
                if !more || !self.active() {
                    break;
                }
            }
            if progress
                .error
                .as_ref()
                .is_some_and(|error| error.state == State::Retrying)
            {
                let last = waits.get(&key).map_or(EVERY / 2, |wait| wait.last);
                let last = (last * 2).min(LONGEST_WAIT);
                let until = Instant::now() + last;
                waits.insert(key, Wait { until, last });
            } else {
                waits.remove(&key);
            }
        }
    }

    /// Sends the next page of the index `meta` and brings `progress` up to date. Returns whether there is more to send
    /// now.
    async fn step(&self, rule: &Rule, meta: &IndexMeta, progress: &mut Progress) -> bool {
        match self.try_step(rule, meta, progress).await {
            Ok(more) => more,
            Err(failure) => {
                if progress.error.as_ref() != Some(&failure) {
                    tracing::warn!(
                        "forwarding [{}] to [{}]: {}: {}",
                        meta.name,
                        rule.target,
                        failure.kind,
                        failure.reason
                    );
                }
                progress.error = Some(failure);
                false
            }
        }
    }

    async fn try_step(
        &self,
        rule: &Rule,
        meta: &IndexMeta,
        progress: &mut Progress,
    ) -> Result<bool, Failure> {
        let forwarder = &self.node.forwarder;
        let target = forwarder.targets.get(&rule.target).ok_or_else(|| {
            let reason = format!("node [{}] has no target [{}]", self.node.name, rule.target);
            retry("illegal_argument_exception", reason)
        })?;
        self.authorize(rule, &meta.name)?;
        let shards = meta.settings.number_of_shards;
        let terms = self.terms(&meta.uuid, shards);
        let cursor = rewound(progress, &terms, shards)?;
        let page = self.page(&meta.name, cursor.as_deref()).await?;
        progress.visible = page.visible;
        // The page may come from another primary than the terms.
        if self.terms(&meta.uuid, shards) != terms {
            return Ok(false);
        }
        let more = page.more();
        let target_index = rule.target_of(&meta.name);
        let (mut sent, mut skipped, mut error) = (0, 0, None);
        for batch in batches(&page.changes, &terms, &target_index, rule.batch_size) {
            let operations = batch.operations as u64;
            match target.send(batch).await {
                Verdict::Later(failure) => return Err(failure),
                Verdict::Taken {
                    first: Some(failure),
                    ..
                } if rule.on_error == OnError::Stop => return Err(failure),
                Verdict::Taken { refused, first } => {
                    sent += operations - refused;
                    skipped += refused;
                    error = first.or(error);
                }
            }
        }
        progress.cursor = Some(page.next.to_string());
        progress.terms = terms;
        progress.sent += sent;
        progress.skipped += skipped;
        // The last document left out stays on show; what was tried again is over.
        let left_out = progress
            .error
            .take()
            .filter(|error| error.state == State::Running);
        progress.error = error
            .map(|failure| Failure {
                state: State::Running,
                ..failure
            })
            .or(left_out);
        Ok(more)
    }

    /// Checks that the rule's user may read the index `name`.
    fn authorize(&self, rule: &Rule, name: &str) -> Result<(), Failure> {
        let Some(layer) = self.node.forwarder.security.get() else {
            return Ok(());
        };
        let refused = |reason: String| retry("security_exception", reason);
        let Some(user) = &rule.user else {
            return Err(refused(
                "the rule was written while security was off: write it again".to_owned(),
            ));
        };
        security::on_behalf::check(layer, user, CHANGES, name, WHAT)
            .map_err(|err| refused(reason(err).1))
    }

    /// The primary term of each shard; 1 on a single node.
    fn terms(&self, uuid: &str, shards: u32) -> Vec<u64> {
        let state = self.cluster.as_ref().map(|context| context.cluster.state());
        (0..shards)
            .map(|number| {
                state
                    .as_ref()
                    .and_then(|state| state.copies(uuid, number))
                    .map_or(1, |copies| copies.term.max(1))
            })
            .collect()
    }

    /// The next page of the index `name`.
    async fn page(&self, name: &str, since: Option<&str>) -> Result<Page, Failure> {
        let read = if let Some(context) = &self.cluster {
            crate::cluster::feed::changes(
                &context.cluster,
                &self.engine,
                name,
                since,
                MAX_SIZE,
                &Reader::default(),
            )
            .await
        } else {
            let (engine, name) = (Arc::clone(&self.engine), name.to_owned());
            let since = since.map(str::to_owned);
            blocking(move || engine.changes(&name, since.as_deref(), MAX_SIZE, |_| Ok(None)))
                .await
                .map_err(axum::response::IntoResponse::into_response)
        };
        let response = match read {
            Ok((_, page)) => return Ok(page),
            Err(response) => response,
        };
        // Deletes are lost, or the index is another one: only its user can tell whether to start again.
        let gone = matches!(
            response.status(),
            StatusCode::GONE | StatusCode::BAD_REQUEST
        );
        let state = if gone {
            State::Stopped
        } else {
            State::Retrying
        };
        let kind = if gone { EXPIRED } else { "feed_exception" };
        let reason = crate::ccr::follow::reason(response).await;
        Err(Failure {
            state,
            ..retry(kind, reason)
        })
    }

    /// Applies `edit` to rule `name` and publishes it, unless the API changed the rule since `generation`. Returns
    /// whether it did not.
    async fn update(&self, name: &str, generation: u64, edit: impl FnOnce(&mut Rule)) -> bool {
        let _metadata = match &self.cluster {
            Some(context) => Some(context.cluster.lock_metadata().await),
            None => None,
        };
        let dir = &self.node.data_dir;
        let edited = {
            let _file = self.node.forwarder.lock();
            store::load(dir).and_then(|mut rules| {
                let Some(rule) = rules
                    .get_mut(name)
                    .filter(|rule| rule.generation == generation && !rule.paused)
                else {
                    return Ok(false);
                };
                edit(rule);
                store::save(dir, &rules).map(|()| true)
            })
        };
        let published = match (edited, &self.cluster) {
            (Ok(true), Some(context)) => {
                crate::cluster::sync::publish(&context.cluster, &self.engine, &self.node)
                    .await
                    .map(|_| true)
            }
            (edited, _) => edited.map_err(|err| err.to_string()),
        };
        published.unwrap_or_else(|err| {
            tracing::warn!("forwarding: cannot store the progress of [{name}]: {err}");
            false
        })
    }
}

/// The cursor to read from: that of `progress`, [`REWIND`] operations earlier in each shard whose primary `terms` says
/// has changed.
fn rewound(progress: &Progress, terms: &[u64], shards: u32) -> Result<Option<String>, Failure> {
    let Some(text) = progress
        .cursor
        .as_deref()
        .filter(|_| progress.terms != terms)
    else {
        return Ok(progress.cursor.clone());
    };
    let Cursor(mut positions) = Cursor::parse(Some(text), shards)
        .map_err(|err| retry("illegal_argument_exception", err.reason))?;
    for (number, position) in positions.iter_mut().enumerate() {
        if progress.terms.get(number) != terms.get(number) {
            // The deletes that the target has are not asked for again, so a new primary may lack them.
            let horizon = position.floor().unwrap_or_default();
            *position = Position::new(position.seq_no.saturating_sub(REWIND), horizon);
        }
    }
    Ok(Some(Cursor(positions).to_string()))
}

/// The type and reason of an error.
pub(super) fn reason(error: OpenSearchError) -> (String, String) {
    let body = error.body();
    let text = |field: &str| body["error"][field].as_str().unwrap_or_default().to_owned();
    (text("type"), text("reason"))
}

#[cfg(test)]
mod tests;
