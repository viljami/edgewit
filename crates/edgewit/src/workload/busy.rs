//! Admission control (ADR 0450): a node whose processors or disk are busy answers 429 to new searches and document writes,
//! before it does any of the work. [`watch`] looks at the node twice a second ([`usage`]); [`refuse_search`] and
//! [`refuse_write`] stand where a node begins its part of a search and a shard's part of a write.
//!
//! What runs already goes on: the next page of a scroll, the writes of a reindex, what a replica gets from its primary. Reads
//! of a document by its id and the APIs of the cluster are never refused.
//!
//! The processors and the disk are the machine's, so there is one [`Control`] for the process.

use std::{
    path::PathBuf,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use edgewit_core::{
    aggs::values::to_f64,
    error::{ErrorKind, IndexError},
};
use serde_json::{Map, Value, json};
use tokio::time::MissedTickBehavior;

use super::{pressure::settings::Mode, state::lock};

mod disks;
pub mod settings;
mod usage;

use settings::Rules;
use usage::Usage;

/// What a node may be short of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resource {
    Cpu,
    Io,
}

impl Resource {
    const ALL: [Self; 2] = [Self::Cpu, Self::Io];

    const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Io => "IO",
        }
    }
}

/// What a node may refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Search,
    Indexing,
}

impl Work {
    /// Its name in the counts and in the error, and the action that the error names.
    const fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Search => ("search", "SEARCH", "indices:data/read/search[phase/query]"),
            Self::Indexing => ("indexing", "INDEXING", "indices:data/write/bulk[s][p]"),
        }
    }
}

/// What the node knows of its use, and what it refused.
#[derive(Debug, Default)]
struct Control {
    /// Whether any use is looked at, so that a node without admission control takes no lock.
    is_on: AtomicBool,
    rules: Mutex<Rules>,
    usage: Mutex<Usage>,
    /// What was refused, or would have been, because of each resource, for each kind of work.
    refused: [[AtomicU64; 2]; 2],
}

static NODE: LazyLock<Control> = LazyLock::new(Control::default);

impl Control {
    fn set(&self, rules: Rules) {
        *lock(&self.rules) = rules;
        self.is_on.store(rules.is_on(), Ordering::Relaxed);
    }

    /// # Errors
    ///
    /// OpenSearch's 429 when a resource is used up to its limit for `work`, in the mode for it.
    fn admit(&self, work: Work) -> Result<(), IndexError> {
        if !self.is_on.load(Ordering::Relaxed) {
            return Ok(());
        }
        let rules = *lock(&self.rules);
        for resource in Resource::ALL {
            let mode = rules.mode(resource);
            if mode == Mode::Disabled {
                continue;
            }
            let used = lock(&self.usage).of(resource);
            let limit = rules.limit(resource, work);
            if !used.is_some_and(|used| used >= to_f64(limit)) {
                continue;
            }
            self.refused[resource as usize][work as usize].fetch_add(1, Ordering::Relaxed);
            if mode == Mode::Enforced {
                let (_, kind, action) = work.names();
                let name = resource.name();
                return Err(IndexError::of(
                    ErrorKind::RejectedExecutionException,
                    format!(
                        "{name} usage admission controller rejected the request for action [{action}] as {name} limit \
                         reached for action-type [{kind}]"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// The `admission_control` of `_nodes/stats`: only what was refused at least once is there, as in OpenSearch.
    fn stats(&self) -> Value {
        let counts = |resource: Resource| {
            let counts = [Work::Search, Work::Indexing].map(|work| {
                let count = &self.refused[resource as usize][work as usize];
                (work.names().0.to_owned(), count.load(Ordering::Relaxed))
            });
            let counts = counts.into_iter().filter(|(_, count)| *count > 0);
            let counts: Map<String, Value> =
                counts.map(|(name, count)| (name, count.into())).collect();
            json!({"transport": {"rejection_count": counts}})
        };
        json!({
            "global_cpu_usage": counts(Resource::Cpu),
            "global_io_usage": counts(Resource::Io),
        })
    }
}

/// Puts the settings in effect: `set` gives the value of one that is set, `value` that or its default.
pub(crate) fn set(set: impl Fn(&str) -> Option<String>, value: impl Fn(&str) -> String) {
    NODE.set(Rules::read(set));
    lock(&NODE.usage).resize(value);
}

/// Refuses a node's part of a search when the node is too busy.
///
/// # Errors
///
/// OpenSearch's 429, as every shard's failure.
pub(crate) fn refuse_search() -> Result<(), IndexError> {
    NODE.admit(Work::Search).map_err(IndexError::on_no_shard)
}

/// Refuses a shard's part of a write when the node is too busy.
///
/// # Errors
///
/// OpenSearch's 429.
pub(crate) fn refuse_write() -> Result<(), IndexError> {
    NODE.admit(Work::Indexing)
}

/// The `admission_control` of `_nodes/stats`.
pub(crate) fn stats() -> Value {
    NODE.stats()
}

/// The `resource_usage_stats` of `_nodes/stats` for the node `id`.
pub(crate) fn usage_stats(id: &str) -> Value {
    lock(&NODE.usage).stats(id)
}

/// Looks at the node, whose data is in `data_dir`, for as long as the process runs.
pub async fn watch(data_dir: PathBuf) {
    let device = usage::device(&data_dir);
    let mut tick = tokio::time::interval(usage::INTERVAL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        lock(&NODE.usage).look(device);
    }
}

#[cfg(test)]
mod tests;
