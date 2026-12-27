//! The tasks of this node (ADR 0041): each `_reindex`, `_delete_by_query` and `_update_by_query` runs as a task that
//! `GET /_tasks` lists while it runs and `POST /_tasks/{id}/_cancel` stops before its next batch. With
//! `wait_for_completion=false` the request answers `{"task": "<node>:<id>"}` at once, and `GET /_tasks/{id}` shows the
//! task's counters, then its response or error once it is done. Results are kept in memory, the last
//! [`KEPT`] of them, not in a `.tasks` index: a restart forgets them. In a cluster a request runs on every data node
//! as one task each, under a parent task on the coordinating node (ADR 0098).
//! <https://docs.opensearch.org/3.10/api-reference/tasks/>

pub mod api;
pub mod rethrottle;

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use edgewit_core::progress::{Progress, Rate};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::opaque_id;

/// How many finished tasks keep their result.
pub const KEPT: usize = 1000;

/// The header a coordinating node sends with each node's part of a task it runs over the cluster: the parent task's
/// id, `<node>:<number>` (ADR 0098). Only the cluster transport sets it; a client's is removed.
pub const PARENT: &str = "x-edgewit-parent-task";

/// A task's end: its response, or its error (OpenSearch's `error` object).
pub type Outcome = Result<Value, Value>;

/// The tasks of this node.
#[derive(Debug)]
pub struct Tasks {
    node: String,
    next: AtomicU64,
    entries: Mutex<BTreeMap<u64, Entry>>,
}

#[derive(Debug)]
struct Entry {
    action: &'static str,
    description: String,
    start_millis: u64,
    started: Instant,
    /// `None`: a task that cannot be cancelled and has no counters (listing tasks).
    progress: Option<Arc<Progress>>,
    /// Set once it is done and its result is kept.
    finished: Option<(Outcome, u64)>,
    /// The task on the coordinating node that this one is a part of (ADR 0098).
    parent: Option<String>,
    /// What the client called its request.
    opaque_id: Option<String>,
    done: watch::Sender<bool>,
}

/// What a task shows of itself: with `detailed`, its description and counters too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Brief,
    Detailed,
}

impl Tasks {
    /// The tasks of the node with id `node`.
    #[must_use]
    pub fn new(node: &str) -> Self {
        Self {
            node: node.to_owned(),
            next: AtomicU64::new(1),
            entries: Mutex::default(),
        }
    }

    /// The node's id, the first part of its task ids.
    #[must_use]
    pub fn node(&self) -> &str {
        &self.node
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a task for `action`; `cancellable` ones get the [`Progress`] the work reports to and watches.
    pub fn start(&self, action: &'static str, description: String, cancellable: bool) -> Started {
        self.start_under(action, description, cancellable, None)
    }

    /// [`Tasks::start`] for a part of task `parent` of another node (ADR 0098).
    pub fn start_under(
        &self,
        action: &'static str,
        description: String,
        cancellable: bool,
        parent: Option<String>,
    ) -> Started {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let progress = cancellable.then(Arc::default);
        let start_millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        let (done, _) = watch::channel(false);
        self.entries().insert(
            id,
            Entry {
                action,
                description,
                start_millis,
                started: Instant::now(),
                progress: progress.clone(),
                finished: None,
                parent,
                opaque_id: opaque_id::current(),
                done,
            },
        );
        Started { id, progress }
    }

    /// Ends task `id`: with `outcome` it is kept to be read, with `None` it is forgotten. Once more than [`KEPT`]
    /// results are kept, the oldest goes.
    pub fn finish(&self, id: u64, outcome: Option<Outcome>) {
        let mut entries = self.entries();
        let Some(entry) = entries.get_mut(&id) else {
            return;
        };
        entry.done.send_replace(true);
        match outcome {
            Some(outcome) => {
                let nanos = u64::try_from(entry.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
                entry.finished = Some((outcome, nanos));
            }
            None => {
                entries.remove(&id);
            }
        }
        let kept: Vec<u64> = entries
            .iter()
            .filter(|(_, entry)| entry.finished.is_some())
            .map(|(id, _)| *id)
            .collect();
        for old in kept.iter().take(kept.len().saturating_sub(KEPT)) {
            entries.remove(old);
        }
    }

    /// `GET /_tasks/{id}`'s answer for task `id`: `completed`, `task`, and `response` or `error` once done.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<Value> {
        let entries = self.entries();
        let entry = entries.get(&id)?;
        let mut out = json!({
            "completed": entry.finished.is_some(),
            "task": self.info(id, entry, Detail::Detailed),
        });
        match &entry.finished {
            Some((Ok(response), _)) => out["response"] = response.clone(),
            Some((Err(error), _)) => out["error"] = error.clone(),
            None => {}
        }
        Some(out)
    }

    /// A receiver that turns `true` once task `id` is done, if it is known.
    #[must_use]
    pub fn watch(&self, id: u64) -> Option<watch::Receiver<bool>> {
        self.entries().get(&id).map(|entry| entry.done.subscribe())
    }

    /// The running tasks whose action and parent `wanted` accepts, by id, as `GET /_tasks` shows them.
    #[must_use]
    pub fn running(
        &self,
        wanted: impl Fn(&str, Option<&str>) -> bool,
        detail: Detail,
    ) -> BTreeMap<u64, Value> {
        self.entries()
            .iter()
            .filter(|(_, entry)| {
                entry.finished.is_none() && wanted(entry.action, entry.parent.as_deref())
            })
            .map(|(id, entry)| (*id, self.info(*id, entry, detail)))
            .collect()
    }

    /// Asks the running tasks whose action `wanted` accepts, and `only` names when it names one, to stop, and
    /// returns them as they are now. A task that cannot be cancelled is left alone.
    pub fn cancel(
        &self,
        only: Option<u64>,
        wanted: impl Fn(&str, Option<&str>) -> bool,
    ) -> BTreeMap<u64, Value> {
        let entries = self.entries();
        entries
            .iter()
            .filter(|(id, entry)| {
                entry.finished.is_none()
                    && only.is_none_or(|only| only == **id)
                    && wanted(entry.action, entry.parent.as_deref())
            })
            .filter_map(|(id, entry)| {
                entry.progress.as_ref()?.cancel();
                Some((*id, self.info(*id, entry, Detail::Brief)))
            })
            .collect()
    }

    /// Forgets the result of task `id`.
    pub fn delete(&self, id: u64) -> Deletion {
        let mut entries = self.entries();
        match entries.get(&id) {
            None => Deletion::Missing,
            Some(entry) if entry.finished.is_none() => Deletion::Running,
            Some(_) => {
                entries.remove(&id);
                Deletion::Deleted
            }
        }
    }

    /// Sets the rate of the running bulk jobs that `wanted` accepts by id and parent, and returns them as they are now.
    pub fn rethrottle(
        &self,
        rate: Rate,
        wanted: impl Fn(u64, Option<&str>) -> bool,
    ) -> BTreeMap<u64, Value> {
        let entries = self.entries();
        let running = entries.iter().filter(|(id, entry)| {
            entry.finished.is_none() && wanted(**id, entry.parent.as_deref())
        });
        running
            .filter_map(|(id, entry)| {
                entry.progress.as_ref()?.pace().set(rate);
                Some((*id, self.info(*id, entry, Detail::Detailed)))
            })
            .collect()
    }

    /// Sets the description of task `id`, which a parent task takes from its part on this node (ADR 0098).
    pub fn describe(&self, id: u64, description: String) {
        if let Some(entry) = self.entries().get_mut(&id) {
            entry.description = description;
        }
    }

    /// Whether task `id` is known, running or kept.
    #[must_use]
    pub fn contains(&self, id: u64) -> bool {
        self.entries().contains_key(&id)
    }

    fn info(&self, id: u64, entry: &Entry, detail: Detail) -> Value {
        let nanos = entry.finished.as_ref().map_or_else(
            || u64::try_from(entry.started.elapsed().as_nanos()).unwrap_or(u64::MAX),
            |(_, nanos)| *nanos,
        );
        let mut out = json!({
            "node": self.node,
            "id": id,
            "type": "transport",
            "action": entry.action,
        });
        if detail == Detail::Detailed {
            if let Some(progress) = &entry.progress {
                out["status"] = status(progress);
            }
            out["description"] = entry.description.as_str().into();
        }
        out["start_time_in_millis"] = entry.start_millis.into();
        out["running_time_in_nanos"] = nanos.into();
        out["cancellable"] = entry.progress.is_some().into();
        out["cancelled"] = entry
            .progress
            .as_ref()
            .is_some_and(|progress| progress.is_cancelled())
            .into();
        if let Some(parent) = &entry.parent {
            out["parent_task_id"] = parent.as_str().into();
        }
        out["headers"] = json!({});
        if let Some(id) = &entry.opaque_id {
            out["headers"][opaque_id::HEADER] = id.as_str().into();
        }
        out
    }
}

/// What became of a request to forget a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deletion {
    Deleted,
    Running,
    Missing,
}

/// A task just started: its id, and the progress its work reports to.
#[derive(Debug)]
pub struct Started {
    pub id: u64,
    pub progress: Option<Arc<Progress>>,
}

/// A by-query or reindex task's `status`, as OpenSearch shows it.
#[must_use]
pub fn status(progress: &Progress) -> Value {
    let status = progress.status();
    let mut shown = json!({
        "total": status.total,
        "updated": status.updated,
        "created": status.created,
        "deleted": status.deleted,
        "batches": status.batches,
        "version_conflicts": status.version_conflicts,
        "noops": status.noops,
        "retries": {"bulk": 0, "search": 0},
    });
    rethrottle::show(progress, &mut shown);
    shown
}

#[cfg(test)]
mod tests;
