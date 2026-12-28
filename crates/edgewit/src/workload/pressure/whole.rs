//! The whole searches that were asked of this node and still run.

use std::{
    fmt,
    sync::{Arc, OnceLock, atomic::AtomicBool},
    time::Instant,
};

use super::{super::admission::Joined, done, watch};
use crate::{insights::cost::Costs, node::Node, tasks::search::Running, workload::state::lock};

/// What stops a search, and why it did.
pub(crate) struct Halt {
    stop: Box<dyn Fn() + Send + Sync>,
    stopped: OnceLock<String>,
}

impl fmt::Debug for Halt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Halt").field(&self.stopped).finish()
    }
}

impl Halt {
    pub(crate) fn new(stop: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            stop,
            stopped: OnceLock::new(),
        }
    }

    /// Stops the search because of `reason`, unless something else stopped it before.
    pub(crate) fn cancel(&self, reason: String) -> bool {
        let is_first = self.stopped.set(reason).is_ok();
        if is_first {
            (self.stop)();
        }
        is_first
    }

    /// Why the search was stopped, if it was.
    pub(crate) fn reason(&self) -> Option<String> {
        self.stopped.get().cloned()
    }
}

/// A search as the look sees it.
#[derive(Debug)]
pub(super) struct Task {
    pub id: String,
    pub group: String,
    pub since: Instant,
    /// What the parts of it cost that are done.
    pub costs: Costs,
    pub halt: Arc<Halt>,
    /// Whether the log names it already.
    pub is_named: AtomicBool,
}

/// A search that runs until this is dropped.
pub(crate) struct Whole {
    node: Arc<Node>,
    number: u64,
    task: Arc<Task>,
    /// Its place among the tasks.
    _listed: Running,
}

impl Whole {
    /// Counts `joined`, which is `listed` and stopped by `halt`, as running.
    pub(crate) fn start(joined: &Joined, listed: Running, halt: Arc<Halt>) -> Self {
        let node = Arc::clone(joined.node());
        let task = Arc::new(Task {
            id: listed.id(),
            group: joined.id().to_owned(),
            since: Instant::now(),
            costs: joined.costs().clone(),
            halt,
            is_named: AtomicBool::new(false),
        });
        let number = listed.number;
        let running = Arc::clone(&task);
        lock(&node.workload.pressure)
            .running
            .insert(number, running);
        watch(&node);
        Self {
            node,
            number,
            task,
            _listed: listed,
        }
    }

    /// Why it was stopped, if it was.
    pub(crate) fn reason(&self) -> Option<String> {
        self.task.halt.reason()
    }
}

impl Drop for Whole {
    fn drop(&mut self) {
        lock(&self.node.workload.pressure)
            .running
            .remove(&self.number);
        let (_, bytes) = self.task.costs.of(&self.node.id);
        let is_stopped = self.task.halt.reason().is_some();
        done(&self.node, true, bytes, is_stopped);
    }
}
