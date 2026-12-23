//! OpenSearch's `search` thread pool (ADR 0125): how many searches run at once, how many more may wait for their turn,
//! and what `_nodes/stats` and `_cat/thread_pool` show of them. A search past both is refused with a 429, so a node
//! that gets more searches than it can run keeps answering.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/thread-pool-settings/>

use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use serde_json::{Value, json};
use tokio::sync::oneshot;

/// The setting for how many searches run at once, read when the node starts.
pub const SIZE: &str = "thread_pool.search.size";

/// The setting for how many searches may wait; any negative number is no limit.
pub const QUEUE_SIZE: &str = "thread_pool.search.queue_size";

/// OpenSearch's queue.
pub const DEFAULT_QUEUE_SIZE: i64 = 1000;

/// The node's pool: every search of the process runs in it.
static NODE: Pool = Pool::new();

/// The pool of this node's searches.
#[must_use]
pub fn node() -> &'static Pool {
    &NODE
}

/// OpenSearch's size of the pool on a machine with `cores`.
#[must_use]
pub const fn default_size(cores: usize) -> usize {
    cores * 3 / 2 + 1
}

/// Why a search did not get into the queue.
#[derive(Debug)]
pub(crate) struct Refused(pub String);

/// The searches that run and wait.
#[derive(Debug)]
pub struct Pool(Mutex<State>);

#[derive(Debug)]
struct State {
    node_name: String,
    /// `None` until the node is configured: the default for this machine.
    size: Option<usize>,
    /// The queue size of the configuration, and the one `_cluster/settings` puts in its place.
    configured_queue: i64,
    set_queue: Option<i64>,
    waiting: VecDeque<oneshot::Sender<Slot>>,
    active: usize,
    largest: usize,
    completed: u64,
    rejected: u64,
    waited_nanos: u64,
}

impl State {
    fn size(&self) -> usize {
        self.size.unwrap_or_else(|| {
            default_size(std::thread::available_parallelism().map_or(1, usize::from))
        })
    }

    fn queue_size(&self) -> i64 {
        self.set_queue.unwrap_or(self.configured_queue)
    }

    /// How many searches wait; those whose client left do not.
    fn queued(&mut self) -> usize {
        self.waiting.retain(|search| !search.is_closed());
        self.waiting.len()
    }

    fn is_full(&mut self) -> bool {
        self.active >= self.size()
            && usize::try_from(self.queue_size()).is_ok_and(|size| self.queued() >= size)
    }

    /// Whether a search may run now, counted when it may.
    fn start(&mut self) -> bool {
        let free = self.active < self.size();
        if free {
            self.active += 1;
            self.largest = self.largest.max(self.active);
        }
        free
    }

    /// OpenSearch's words for a refused search, without the addresses of its Java objects.
    fn refusal(&mut self) -> String {
        let queued = self.queued();
        format!(
            "rejected execution of org.opensearch.common.util.concurrent.TimedRunnable on \
             QueueResizableOpenSearchThreadPoolExecutor[name = {}/search, queue capacity = {}, \
             org.opensearch.common.util.concurrent.QueueResizableOpenSearchThreadPoolExecutor[Running, pool size = {}, \
             active threads = {}, queued tasks = {queued}, completed tasks = {}]]",
            self.node_name,
            self.queue_size(),
            self.largest,
            self.active,
            self.completed,
        )
    }
}

impl Pool {
    const fn new() -> Self {
        Self(Mutex::new(State {
            node_name: String::new(),
            size: None,
            configured_queue: DEFAULT_QUEUE_SIZE,
            set_queue: None,
            waiting: VecDeque::new(),
            active: 0,
            largest: 0,
            completed: 0,
            rejected: 0,
            waited_nanos: 0,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the node's name and what its configuration says.
    pub fn configure(&self, node_name: &str, size: usize, queue_size: i64) {
        let mut state = self.lock();
        node_name.clone_into(&mut state.node_name);
        state.size = Some(size);
        state.configured_queue = queue_size;
    }

    /// Puts `size` in the place of the configured queue size, or that one back.
    pub fn set_queue_size(&self, size: Option<i64>) {
        self.lock().set_queue = size;
    }

    /// The configured size and queue size.
    #[must_use]
    pub fn configured(&self) -> (usize, i64) {
        let state = self.lock();
        (state.size(), state.configured_queue)
    }

    /// Whether a search that comes now is refused.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.lock().is_full()
    }

    /// How many searches wait.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.lock().queued()
    }

    /// `thread_pool.search` of `_nodes/stats`. Threads come and go with the searches, so `threads` is the most that
    /// ran at once, which is how many OpenSearch would keep.
    #[must_use]
    pub fn stats(&self) -> Value {
        let mut state = self.lock();
        json!({
            "threads": state.largest,
            "queue": state.queued(),
            "active": state.active,
            "rejected": state.rejected,
            "largest": state.largest,
            "completed": state.completed,
            "total_wait_time_in_nanos": state.waited_nanos,
        })
    }

    /// Waits for a client's search to have its turn.
    ///
    /// # Errors
    ///
    /// As many searches run and wait as may.
    pub(crate) async fn enter(&'static self) -> Result<Slot, Refused> {
        let turn = {
            let mut state = self.lock();
            if state.is_full() {
                state.rejected += 1;
                return Err(Refused(state.refusal()));
            }
            self.turn(&mut state)
        };
        Ok(self.taken(turn).await)
    }

    /// Waits for a search to have its turn, however many wait already: another node's client is waiting for it, and
    /// that node has let it in.
    pub(crate) async fn wait(&'static self) -> Slot {
        let turn = self.turn(&mut self.lock());
        self.taken(turn).await
    }

    /// A thread now, or a place at the end of the queue.
    fn turn(&'static self, state: &mut State) -> Turn {
        if state.start() {
            return Turn::Now(Slot(self));
        }
        let (search, turn) = oneshot::channel();
        state.waiting.push_back(search);
        Turn::Later(turn, Instant::now())
    }

    async fn taken(&'static self, turn: Turn) -> Slot {
        let (turn, since) = match turn {
            Turn::Now(slot) => return slot,
            Turn::Later(turn, since) => (turn, since),
        };
        // The queue keeps a search until it has its turn or its client has left.
        let Ok(slot) = turn.await else {
            unreachable!("a waiting search was dropped from the queue");
        };
        let nanos = u64::try_from(since.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let mut state = self.lock();
        state.waited_nanos = state.waited_nanos.saturating_add(nanos);
        slot
    }

    /// A search is done: the first that waits takes its place.
    fn leave(&'static self) {
        let mut state = self.lock();
        state.active -= 1;
        state.completed += 1;
        while !state.waiting.is_empty() && state.start() {
            let Some(search) = state.waiting.pop_front() else {
                break;
            };
            // Its client may have left meanwhile; dropping the slot here would lock the pool twice.
            if let Err(slot) = search.send(Slot(self)) {
                std::mem::forget(slot);
                state.active -= 1;
            }
        }
    }
}

/// When a search runs.
enum Turn {
    Now(Slot),
    Later(oneshot::Receiver<Slot>, Instant),
}

/// One running search's place in the pool.
#[derive(Debug)]
pub(crate) struct Slot(&'static Pool);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.leave();
    }
}

#[cfg(test)]
mod tests;
