//! Searches as tasks (ADR 0413): the whole search on the node that was asked, and the part that each node does. Both show what
//! they search for and what they have used, and can be stopped. They are listed until [`Running`] is dropped.

use std::{fmt, sync::Arc};

use edgewit_core::meter::Meter;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Detail, Tasks, Work};
use crate::insights::{cost::nanos, record::Who};

/// The action of a whole search, and of the part of a node.
pub(crate) const WHOLE: &str = "indices:data/read/search";
pub(crate) const PART: &str = "indices:data/read/search[phase/query]";

/// Why a search that somebody stopped has no answer.
pub(crate) const BY_REQUEST: &str = "by user request";

/// What a task of a search does when it is asked to stop.
type Stop = Box<dyn Fn() + Send + Sync>;

/// How a task of a search describes itself. It is asked only when somebody looks.
type Describe = Box<dyn Fn() -> String + Send + Sync>;

/// A search, or the part of it that this node does.
pub(crate) struct Search {
    describe: Describe,
    stop: Stop,
    /// Who asked; none for a part.
    who: Option<Who>,
    /// What a part has used so far.
    meter: Option<Arc<Meter>>,
}

impl fmt::Debug for Search {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Search")
            .field("who", &self.who)
            .field("meter", &self.meter)
            .finish_non_exhaustive()
    }
}

impl Search {
    /// The whole search of `who`.
    pub(crate) fn whole(who: Who, describe: Describe, stop: Stop) -> Self {
        Self {
            describe,
            stop,
            who: Some(who),
            meter: None,
        }
    }

    /// A part of a search, which `meter` measures.
    pub(crate) fn part(meter: Arc<Meter>, describe: Describe, stop: Stop) -> Self {
        Self {
            describe,
            stop,
            who: None,
            meter: Some(meter),
        }
    }

    pub(super) fn stop(&self) {
        (self.stop)();
    }

    pub(super) fn is_part(&self) -> bool {
        self.who.is_none()
    }

    /// What it has used so far: nanoseconds of the processor, and bytes. The whole leaves the work to its parts.
    fn used(&self) -> (u64, u64) {
        self.meter
            .as_ref()
            .map_or((0, 0), |meter| (nanos(meter), meter.bytes()))
    }

    /// Adds to `task` what `detailed` shows.
    pub(super) fn show(&self, task: &mut Value) {
        task["description"] = (self.describe)().into();
        let (cpu, memory) = self.used();
        let used = json!({"cpu_time_in_nanos": cpu, "memory_in_bytes": memory});
        let threads = u8::from(self.meter.is_some());
        task["resource_stats"] = json!({
            "average": used,
            "total": used,
            "min": used,
            "max": used,
            "thread_info": {"thread_executions": threads, "active_threads": threads},
        });
    }
}

/// A task of a search as the nodes tell each other.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Listed {
    /// `<node>:<number>`.
    pub id: String,
    pub node: String,
    pub parent: Option<String>,
    /// The task as `GET /_tasks` shows it.
    pub task: Value,
    pub who: Option<Who>,
    pub nanos: u64,
    pub bytes: u64,
}

/// A search that is listed until this is dropped.
#[derive(Debug)]
pub(crate) struct Running {
    tasks: Arc<Tasks>,
    pub number: u64,
}

impl Running {
    /// The id of the task.
    pub(crate) fn id(&self) -> String {
        format!("{}:{}", self.tasks.node(), self.number)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.tasks.finish(self.number, None);
    }
}

/// Lists `search` among `tasks`, as a part of the task `parent`, if there is one.
pub(crate) fn start(tasks: &Arc<Tasks>, search: Search, parent: Option<String>) -> Running {
    let action = if search.is_part() { PART } else { WHOLE };
    let number = tasks.enter(
        action,
        String::new(),
        Work::Search(Arc::new(search)),
        parent,
    );
    Running {
        tasks: Arc::clone(tasks),
        number,
    }
}

/// The searches among `tasks`, with their descriptions if `is_whole`.
pub(crate) fn listed(tasks: &Tasks, is_whole: bool) -> Vec<Listed> {
    let detail = if is_whole {
        Detail::Detailed
    } else {
        Detail::Brief
    };
    let entries = tasks.entries();
    let searches = entries.iter().filter_map(|(number, entry)| {
        let Work::Search(search) = &entry.work else {
            return None;
        };
        let (nanos, bytes) = if is_whole { search.used() } else { (0, 0) };
        Some(Listed {
            id: format!("{}:{number}", tasks.node),
            node: tasks.node.clone(),
            parent: entry.parent.clone(),
            task: tasks.info(*number, entry, detail),
            who: search.who.clone(),
            nanos,
            bytes,
        })
    });
    searches.collect()
}
