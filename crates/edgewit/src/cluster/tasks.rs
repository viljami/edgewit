//! The cluster manager's task queue (ADR 0061), as OpenSearch's master service keeps one: every metadata change and
//! every command the manager proposes waits in it, by priority and then by arrival, and shows in
//! `GET /_cluster/pending_tasks` and `_cat/pending_tasks` until it is applied. Commands that wait together go to Raft
//! as one batch, so a burst of shard-started or node-join commands costs one log write and one state publication.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use edgewit_cluster::{
    Command, Raft, TypeConfig,
    openraft::{errors::ClientWriteError, raft::WriteOption},
};
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};

/// Why nothing was changed: the node asked is not the manager, or no longer.
pub const NOT_THE_MANAGER: &str = "this node is no longer the cluster manager";

/// The most commands proposed in one batch.
const BATCH: usize = 256;

/// OpenSearch's task priorities, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Immediate,
    Urgent,
    High,
    Normal,
}

impl Priority {
    /// The name OpenSearch shows.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Immediate => "IMMEDIATE",
            Self::Urgent => "URGENT",
            Self::High => "HIGH",
            Self::Normal => "NORMAL",
        }
    }
}

/// A task as `_cluster/pending_tasks` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub insert_order: u64,
    pub priority: Priority,
    pub source: String,
    pub executing: bool,
    pub time_in_queue: Duration,
}

#[derive(Debug)]
struct Entry {
    priority: Priority,
    source: String,
    since: Instant,
    executing: bool,
}

#[derive(Debug, Default)]
struct Registry {
    next: u64,
    entries: BTreeMap<u64, Entry>,
}

/// A command waiting to be proposed, with whoever waits for its state version.
struct Queued {
    command: Command,
    ticket: Option<Ticket>,
    reply: oneshot::Sender<Result<u64, String>>,
}

/// What became of the commands that this node proposed as the manager, since it started.
#[derive(Debug, Default)]
pub struct Updates {
    done: AtomicU64,
    failed: AtomicU64,
    millis: AtomicU64,
}

impl Updates {
    /// How many were applied and how many were not, and the milliseconds that the applied ones took.
    #[must_use]
    pub fn get(&self) -> (u64, u64, u64) {
        let get = |count: &AtomicU64| count.load(Relaxed);
        (get(&self.done), get(&self.failed), get(&self.millis))
    }

    fn note<T, E>(&self, answer: &Result<T, E>, since: Instant) {
        if answer.is_ok() {
            self.done.fetch_add(1, Relaxed);
            let millis = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.millis.fetch_add(millis, Relaxed);
        } else {
            self.failed.fetch_add(1, Relaxed);
        }
    }
}

/// The queue. Proposals go to the task [`run`] drains.
#[derive(Debug)]
pub struct Tasks {
    registry: Arc<Mutex<Registry>>,
    queue: mpsc::UnboundedSender<Queued>,
    pub updates: Arc<Updates>,
}

/// A task in the list until it drops.
#[derive(Debug)]
pub struct Ticket {
    registry: Arc<Mutex<Registry>>,
    order: u64,
}

impl Ticket {
    /// Marks the task as running.
    pub fn start(&self) {
        if let Some(entry) = lock(&self.registry).entries.get_mut(&self.order) {
            entry.executing = true;
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        lock(&self.registry).entries.remove(&self.order);
    }
}

tokio::task_local! {
    /// Set while a metadata request runs as a task of its own: what it proposes is part of it.
    static IN_TASK: ();
}

impl Tasks {
    /// An empty queue, and the batches to give [`run`].
    #[must_use]
    pub fn new() -> (Self, Batches) {
        let (queue, batches) = mpsc::unbounded_channel();
        let updates = Arc::<Updates>::default();
        let tasks = Self {
            registry: Arc::default(),
            queue,
            updates: Arc::clone(&updates),
        };
        (tasks, Batches(batches, updates))
    }

    /// Lists a new task, waiting until [`Ticket::start`].
    #[must_use]
    pub fn track(&self, priority: Priority, source: String) -> Ticket {
        let mut registry = lock(&self.registry);
        registry.next += 1;
        let order = registry.next;
        registry.entries.insert(
            order,
            Entry {
                priority,
                source,
                since: Instant::now(),
                executing: false,
            },
        );
        Ticket {
            registry: Arc::clone(&self.registry),
            order,
        }
    }

    /// The tasks as OpenSearch lists them: those running first, then by priority and arrival.
    #[must_use]
    pub fn pending(&self) -> Vec<Pending> {
        let now = Instant::now();
        let mut pending: Vec<Pending> = lock(&self.registry)
            .entries
            .iter()
            .map(|(&insert_order, entry)| Pending {
                insert_order,
                priority: entry.priority,
                source: entry.source.clone(),
                executing: entry.executing,
                time_in_queue: now.saturating_duration_since(entry.since),
            })
            .collect();
        pending.sort_by_key(|task| (!task.executing, task.priority, task.insert_order));
        pending
    }

    /// Queues `command` and waits for the state version that holds it.
    ///
    /// # Errors
    ///
    /// The queue is closed, or Raft does not commit the command: [`NOT_THE_MANAGER`] when it did not take it, so it
    /// may be proposed again; after any other error it may still be committed.
    pub async fn propose(&self, command: Command) -> Result<u64, String> {
        let ticket = IN_TASK.try_with(|()| ()).is_err().then(|| {
            let (priority, source) = of_command(&command);
            self.track(priority, source)
        });
        let (reply, answer) = oneshot::channel();
        self.queue
            .send(Queued {
                command,
                ticket,
                reply,
            })
            .map_err(|_| "the cluster manager's task queue is closed".to_owned())?;
        answer
            .await
            .map_err(|_| "the cluster manager dropped the task".to_owned())?
    }
}

/// Runs `work`, a metadata request listed as a task of its own: the commands it proposes are part of it and are not
/// listed again.
pub async fn as_task<T>(work: impl Future<Output = T>) -> T {
    IN_TASK.scope((), work).await
}

/// The receiving end of the queue.
pub struct Batches(mpsc::UnboundedReceiver<Queued>, Arc<Updates>);

/// Proposes the queued commands in batches, most urgent first, until the queue closes.
pub async fn run(raft: Raft, Batches(mut queue, updates): Batches) {
    let mut batch = Vec::new();
    while queue.recv_many(&mut batch, BATCH).await > 0 {
        // Stable: commands of one priority keep their order.
        batch.sort_by_key(|queued: &Queued| of_command(&queued.command).0);
        for queued in &batch {
            if let Some(ticket) = &queued.ticket {
                ticket.start();
            }
        }
        let since = Instant::now();
        let (commands, waiting): (Vec<Command>, Vec<_>) = batch
            .drain(..)
            .map(|queued| (queued.command, (queued.ticket, queued.reply)))
            .unzip();
        let mut answers = match raft
            .client_write_many(commands, WriteOption::default())
            .await
        {
            Ok(answers) => answers,
            Err(fatal) => {
                for (_, reply) in waiting {
                    let answer = Err(fatal.to_string());
                    updates.note(&answer, since);
                    let _ = reply.send(answer);
                }
                continue;
            }
        };
        for (ticket, reply) in waiting {
            let answer = match answers.next().await {
                Some(Ok(Ok(written))) => Ok(written.response.version),
                Some(Ok(Err(err))) => Err(why(&err)),
                Some(Err(fatal)) => Err(fatal.to_string()),
                None => Err("Raft stopped".to_owned()),
            };
            updates.note(&answer, since);
            drop(ticket);
            let _ = reply.send(answer);
        }
    }
}

/// Why Raft did not commit a command. A command refused before it was in Raft's log cannot be committed by a later
/// manager either; one that was in the log may be.
fn why(err: &ClientWriteError<TypeConfig>) -> String {
    match err {
        ClientWriteError::ForwardToLeader(_) => NOT_THE_MANAGER.to_owned(),
        _ => err.to_string(),
    }
}

/// The priority and source OpenSearch gives the cluster state update that does what `command` does.
#[must_use]
pub fn of_command(command: &Command) -> (Priority, String) {
    match command {
        Command::Bootstrap { .. } => (Priority::Urgent, "elected-as-cluster-manager".to_owned()),
        Command::Join(member) => (
            Priority::Urgent,
            format!("node-join[{{{}}}{{{}}} join]", member.name, member.id),
        ),
        Command::Live(_) | Command::LiveAt { .. } => (Priority::Immediate, "node-left".to_owned()),
        Command::Tick(_) => (
            Priority::High,
            "assign delayed unassigned shards".to_owned(),
        ),
        Command::Metadata(_) | Command::MetadataDiff(_) => {
            (Priority::Urgent, "update-metadata".to_owned())
        }
        Command::InSync(copy) => (
            Priority::Urgent,
            format!("shard-started [{}][{}]", copy.uuid, copy.shard),
        ),
        Command::Stale(copy) => (
            Priority::High,
            format!("shard-failed [{}][{}]", copy.uuid, copy.shard),
        ),
        Command::Disk(_) => (Priority::High, "disk_threshold_monitor".to_owned()),
        Command::Remove(node) => (Priority::Immediate, format!("node-left [{node}]")),
        Command::Exclude(nodes) if nodes.is_empty() => (
            Priority::Urgent,
            "clear-voting-config-exclusions".to_owned(),
        ),
        Command::Exclude(_) => (Priority::Urgent, "add-voting-config-exclusions".to_owned()),
        Command::Reroute(_) => (Priority::Immediate, "cluster_reroute (api)".to_owned()),
        Command::Restore(_) => (Priority::Normal, "restore[remote_store]".to_owned()),
    }
}

/// The priority and source OpenSearch gives the metadata change a client asks for with `method path`.
#[must_use]
pub fn of_request(method: &str, path: &str) -> (Priority, String) {
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method, segments.as_slice()) {
        (_, ["_alias" | "_aliases", ..] | [_, "_alias" | "_aliases", ..]) => {
            (Priority::Urgent, "index-aliases".to_owned())
        }
        ("PUT", [index]) => (
            Priority::Urgent,
            format!("create-index [{index}], cause [api]"),
        ),
        ("DELETE", [index]) => (Priority::Urgent, format!("delete-index [[{index}]]")),
        (_, [index, "_mapping" | "_mappings"]) => {
            (Priority::High, format!("put-mapping [{index}]"))
        }
        (_, [index, "_settings"]) => (Priority::Urgent, format!("update-settings [[{index}]]")),
        (_, ["_cluster" | "_insights", "settings"] | ["_plugins", "_query", "settings"]) => {
            (Priority::Immediate, "cluster_update_settings".to_owned())
        }
        (_, ["_cluster", "reroute"]) => (Priority::Immediate, "cluster_reroute (api)".to_owned()),
        (_, ["_remotestore", _]) => (Priority::Normal, "restore[remote_store]".to_owned()),
        ("PUT", ["_index_template", name]) => (
            Priority::Urgent,
            format!("create-index-template-v2 [{name}], cause [api]"),
        ),
        ("PUT" | "POST", ["_template", name]) => (
            Priority::Urgent,
            format!("create-index-template [{name}], cause [api]"),
        ),
        ("DELETE", ["_template", name]) => {
            (Priority::Urgent, format!("remove-index-template [{name}]"))
        }
        ("DELETE", ["_scripts", id]) => (Priority::Normal, format!("delete-script-{id}")),
        (_, ["_scripts", id, ..]) => (Priority::Normal, format!("put-script-{id}")),
        ("PUT", ["_ingest", "pipeline", id]) => (Priority::Normal, format!("put-pipeline-{id}")),
        ("DELETE", ["_ingest", "pipeline", id]) => {
            (Priority::Normal, format!("delete-pipeline-{id}"))
        }
        ("PUT", ["_search", "pipeline", id]) => {
            (Priority::Normal, format!("put-search-pipeline-{id}"))
        }
        ("DELETE", ["_search", "pipeline", id]) => {
            (Priority::Normal, format!("delete-search-pipeline-{id}"))
        }
        _ => (Priority::Normal, format!("{method} {path}")),
    }
}

fn lock(registry: &Mutex<Registry>) -> MutexGuard<'_, Registry> {
    registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
