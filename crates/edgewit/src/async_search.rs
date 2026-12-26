//! Asynchronous searches (ADR 0320), as OpenSearch's plugin of that name has them: a search that goes on when its
//! client stops waiting. [`api`] answers the requests; here is what a node knows of its searches. One that runs is in
//! memory, and with `keep_on_completion` its result goes to disk ([`kept`]) when it is done. An id names the node that
//! has the search, so that a request may come to any node of a cluster.
//! <https://docs.opensearch.org/3.10/search-plugins/async/index/>

pub mod api;
pub mod kept;
pub mod limits;
pub mod plain;

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicI64, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    search::now,
};
use edgewit_security::user::User;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{sync::watch, task::AbortHandle};

use crate::node::Node;
use kept::{About, Kept};

const PREFIX: &str = "edgewit-async:";

/// How often expired results are looked for.
const SWEEP: Duration = Duration::from_secs(60);

/// What a search ended with: an answer, or OpenSearch's `error` object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Response(Value),
    Error(Value),
}

/// Whose search it is: the backend roles of the user who sent it; none without security.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner(Option<Vec<String>>);

impl Owner {
    #[must_use]
    pub fn new(user: Option<&User>) -> Self {
        Self(user.map(|user| user.backend_roles.clone()))
    }

    /// Whether `user` may read and delete the search: OpenSearch asks for every backend role of the user who sent it.
    #[must_use]
    pub fn admits(&self, user: Option<&User>) -> bool {
        match (&self.0, user) {
            (Some(roles), Some(user)) => roles.iter().all(|role| user.backend_roles.contains(role)),
            _ => true,
        }
    }
}

/// How far a search is.
#[derive(Debug, Clone)]
pub enum State {
    Running,
    /// Its outcome, and whether that goes to disk.
    Done(Arc<Outcome>, bool),
    /// Deleted, or it ran for too long.
    Cancelled,
}

/// A search in memory.
#[derive(Debug)]
pub struct Active {
    pub started: i64,
    pub expires: AtomicI64,
    /// Whether its result stays when it is done.
    pub keeps: bool,
    /// How many shards it reads.
    pub shards: usize,
    pub owner: Owner,
    since: Instant,
    state: watch::Sender<State>,
    task: OnceLock<AbortHandle>,
}

impl Active {
    /// A search that starts now, for `keep_alive`.
    #[must_use]
    pub fn new(keep_alive: Duration, keeps: bool, shards: usize, owner: Owner) -> Self {
        let started = now();
        Self {
            started,
            expires: AtomicI64::new(after(started, keep_alive)),
            keeps,
            shards,
            owner,
            since: Instant::now(),
            state: watch::Sender::new(State::Running),
            task: OnceLock::new(),
        }
    }

    /// Where it is once it no longer runs, or after `wait`.
    pub async fn settled(&self, wait: Duration) -> State {
        let mut state = self.state.subscribe();
        let ended = state.wait_for(|state| !matches!(state, State::Running));
        let _ = tokio::time::timeout(wait, ended).await;
        self.state.borrow().clone()
    }

    /// Lets [`AsyncSearches::cancel`] stop `task`, which searches.
    pub fn runs_as(&self, task: AbortHandle) {
        // Cancelled before it was known.
        if matches!(*self.state.borrow(), State::Cancelled) {
            task.abort();
        }
        let _ = self.task.set(task);
    }

    /// The answer so far: no hits, and no shard done. OpenSearch shows the shards that are, too.
    fn partial(&self) -> Value {
        json!({
            "took": u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX),
            "timed_out": false,
            "num_reduce_phases": 0,
            "_shards": {"total": self.shards, "successful": 0, "skipped": 0, "failed": 0},
            "hits": {"max_score": null, "hits": []},
        })
    }
}

/// `length` after `time`, in milliseconds.
#[must_use]
pub fn after(time: i64, length: Duration) -> i64 {
    time.saturating_add(i64::try_from(length.as_millis()).unwrap_or(i64::MAX))
}

/// What happened to the searches of a node since it started.
#[derive(Debug, Default)]
struct Counts {
    submitted: AtomicU64,
    initialized: AtomicU64,
    persisted: AtomicU64,
    failed: AtomicU64,
    completed: AtomicU64,
    rejected: AtomicU64,
    persist_failed: AtomicU64,
    cancelled: AtomicU64,
}

/// The asynchronous searches of a node.
#[derive(Debug, Default)]
pub struct AsyncSearches {
    node: String,
    active: Mutex<BTreeMap<String, Arc<Active>>>,
    pub kept: Kept,
    counts: Counts,
}

impl AsyncSearches {
    /// Those of the node with the id `node`, with the results that `data_dir` keeps.
    ///
    /// # Errors
    ///
    /// The results cannot be listed.
    pub fn load(data_dir: &Path, node: &str) -> io::Result<Self> {
        Ok(Self {
            node: node.to_owned(),
            kept: Kept::load(data_dir)?,
            ..Self::default()
        })
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Active>>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `search`, one of at most `most` in memory, and answers its id.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429 when there are `most` already.
    pub fn insert(&self, search: Arc<Active>, most: usize) -> Result<String, IndexError> {
        let random = edgewit_core::id::generate().map_err(|err| {
            IndexError::of(ErrorKind::IoException, format!("cannot make an id: {err}"))
        })?;
        let id = URL_SAFE_NO_PAD.encode(format!("{PREFIX}{random}@{}", self.node));
        self.counts.submitted.fetch_add(1, Relaxed);
        let mut active = self.lock();
        if active.len() >= most {
            self.counts.rejected.fetch_add(1, Relaxed);
            return Err(IndexError::of(
                ErrorKind::RejectedExecutionException,
                format!(
                    "Trying to create too many concurrent searches. Must be less than or equal to: [{most}]. This limit \
                     can be set by changing the [{}] settings.",
                    limits::CONCURRENT
                ),
            ));
        }
        self.counts.initialized.fetch_add(1, Relaxed);
        active.insert(id.clone(), search);
        Ok(id)
    }

    /// The search `id`, if it is in memory.
    #[must_use]
    pub fn active(&self, id: &str) -> Option<Arc<Active>> {
        self.lock().get(id).cloned()
    }

    /// Ends the search `id` with `outcome`, and keeps it if the search `keeps` its result, for which this waits for the
    /// disk. `plain` is the outcome as a later request reads it.
    pub fn finish(&self, id: &str, outcome: Outcome, plain: &Outcome, keeps_failures: bool) {
        let failed = matches!(outcome, Outcome::Error(_));
        let (search, keeps) = {
            let mut active = self.lock();
            // Without it, someone deleted the search.
            let Some(search) = active.get(id).cloned() else {
                return;
            };
            let keeps = search.keeps && (!failed || keeps_failures);
            if !keeps {
                active.remove(id);
            }
            (search, keeps)
        };
        let counter = if failed {
            &self.counts.failed
        } else {
            &self.counts.completed
        };
        counter.fetch_add(1, Relaxed);
        search
            .state
            .send_replace(State::Done(Arc::new(outcome), keeps));
        if keeps {
            self.keep(id, &search, plain);
        }
    }

    /// Moves the search `id` from memory to disk.
    fn keep(&self, id: &str, search: &Active, outcome: &Outcome) {
        loop {
            let expires = search.expires.load(Relaxed);
            let about = About {
                started: search.started,
                expires,
                owner: search.owner.clone(),
            };
            if let Err(err) = self.kept.insert(id, about, outcome.clone()) {
                tracing::error!("cannot keep the result of an asynchronous search: {err}");
                self.counts.persist_failed.fetch_add(1, Relaxed);
                self.lock().remove(id);
                return;
            }
            let mut active = self.lock();
            if !active.contains_key(id) {
                // Deleted while it was written.
                drop(active);
                self.kept.remove(id);
                return;
            }
            // Unless a request changed it since.
            if search.expires.load(Relaxed) == expires {
                active.remove(id);
                self.counts.persisted.fetch_add(1, Relaxed);
                return;
            }
        }
    }

    /// Forgets the search `id` if it is in memory, and stops it if it runs: whether it was there.
    pub fn cancel(&self, id: &str) -> bool {
        let Some(search) = self.lock().remove(id) else {
            return false;
        };
        let was_running = search.state.send_if_modified(|state| {
            let runs = matches!(state, State::Running);
            if runs {
                *state = State::Cancelled;
            }
            runs
        });
        if was_running {
            self.counts.cancelled.fetch_add(1, Relaxed);
            if let Some(task) = search.task.get() {
                task.abort();
            }
        }
        true
    }

    /// Whether `user` may use the search `id`, which has to exist, and not to have expired before `now`.
    #[must_use]
    pub fn admits(&self, id: &str, user: Option<&User>, now: i64) -> bool {
        let active = self
            .active(id)
            .map(|search| (search.expires.load(Relaxed), search.owner.clone()));
        let found = active.or_else(|| {
            let about = self.kept.about(id)?;
            Some((about.expires, about.owner))
        });
        found.is_some_and(|(expires, owner)| expires > now && owner.admits(user))
    }

    /// Forgets the searches and deletes the results that expired before `now`.
    pub fn sweep(&self, now: i64) {
        let expired: Vec<String> = self
            .lock()
            .iter()
            .filter(|(_, search)| search.expires.load(Relaxed) <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.cancel(&id);
        }
        self.kept.sweep(now);
    }

    /// `asynchronous_search_stats`, as OpenSearch counts them.
    #[must_use]
    pub fn stats(&self) -> Value {
        let running = self
            .lock()
            .values()
            .filter(|search| matches!(*search.state.borrow(), State::Running))
            .count();
        let counts = &self.counts;
        json!({
            "submitted": counts.submitted.load(Relaxed),
            "initialized": counts.initialized.load(Relaxed),
            "running_current": running,
            "persisted": counts.persisted.load(Relaxed),
            "search_failed": counts.failed.load(Relaxed),
            "search_completed": counts.completed.load(Relaxed),
            "rejected": counts.rejected.load(Relaxed),
            "persist_failed": counts.persist_failed.load(Relaxed),
            "cancelled": counts.cancelled.load(Relaxed),
        })
    }
}

/// The node that has the search `id`, if it is an id of one.
#[must_use]
pub fn node_of(id: &str) -> Option<String> {
    let text = String::from_utf8(URL_SAFE_NO_PAD.decode(id).ok()?).ok()?;
    let (_, node) = text.strip_prefix(PREFIX)?.split_once('@')?;
    Some(node.to_owned())
}

/// OpenSearch's 404 for a search that is not there, or that is someone else's.
#[must_use]
pub fn missing(id: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceNotFoundException,
        format!("Either the resource [{id}] does not exist or you do not have access"),
    )
}

/// Lets results go when they expire, for as long as the node runs.
pub async fn sweeper(node: Arc<Node>) {
    let mut tick = tokio::time::interval(SWEEP);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let searches = Arc::clone(&node.async_searches);
        if let Err(panicked) = tokio::task::spawn_blocking(move || searches.sweep(now())).await {
            std::panic::resume_unwind(panicked.into_panic());
        }
    }
}

#[cfg(test)]
mod tests;
