//! One search among the top ones, and how the answer shows it.

use std::collections::BTreeMap;

use edgewit_core::id;
use edgewit_security::Subject;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Asked, cost::Usage};

/// What the searches are compared by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Metric {
    /// Milliseconds.
    Latency,
    /// Nanoseconds of the processor, on all nodes.
    Cpu,
    /// Bytes, on all nodes.
    Memory,
}

impl Metric {
    pub(crate) const ALL: [Self; 3] = [Self::Latency, Self::Cpu, Self::Memory];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Latency => "latency",
            Self::Cpu => "cpu",
            Self::Memory => "memory",
        }
    }
}

/// What a search cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cost {
    latency: u64,
    cpu: u64,
    memory: u64,
    usages: Vec<Usage>,
}

impl Cost {
    pub(super) fn new(latency: u64, usages: Vec<Usage>) -> Self {
        Self {
            latency,
            cpu: usages.iter().map(|usage| usage.nanos).sum(),
            memory: usages.iter().map(|usage| usage.bytes).sum(),
            usages,
        }
    }

    pub(crate) const fn of(&self, metric: Metric) -> u64 {
        match metric {
            Metric::Latency => self.latency,
            Metric::Cpu => self.cpu,
            Metric::Memory => self.memory,
        }
    }
}

/// Who asked, and where.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Who {
    /// The node that was asked.
    pub node: String,
    /// The id of the workload group.
    pub group: String,
    /// The client's own name for the request.
    pub label: Option<String>,
    /// The user, their roles and their backend roles.
    pub user: Option<(String, Vec<String>, Vec<String>)>,
}

impl Who {
    pub(crate) fn with_user(mut self, subject: Option<&Subject>) -> Self {
        self.user = subject.map(|subject| {
            let user = &subject.user;
            let roles = subject.roles().iter().cloned().collect();
            (user.name.clone(), roles, user.backend_roles.clone())
        });
        self
    }
}

/// A search among the top ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub id: String,
    /// When it started, in epoch milliseconds.
    pub at: u64,
    pub cost: Cost,
    who: Who,
    indices: Vec<String>,
    source: String,
    is_truncated: bool,
    dfs: bool,
    /// The shards that the answer tells of; 0 when it failed.
    shards: u64,
    failed: bool,
}

impl Record {
    /// The search `asked` of `who`, with its cost and its answer, if it has one. The source has up to `longest` characters.
    pub(super) fn new(
        asked: &Asked,
        who: Who,
        (cost, answer): (Cost, Option<&Value>),
        longest: usize,
    ) -> Self {
        // Without the spaces that it was sent with.
        let source = serde_json::from_slice::<Value>(&asked.source);
        let mut source = source.map_or_else(|_| "{}".to_owned(), |source| source.to_string());
        let end = source.char_indices().nth(longest).map(|(end, _)| end);
        if let Some(end) = end {
            source.truncate(end);
        }
        let indices = asked.indices.split(',').filter(|index| !index.is_empty());
        Self {
            id: id::uuid().unwrap_or_default(),
            at: asked.at,
            cost,
            who,
            indices: indices.map(str::to_owned).collect(),
            source,
            is_truncated: end.is_some(),
            dfs: asked.dfs,
            shards: answer
                .and_then(|answer| answer["_shards"]["total"].as_u64())
                .unwrap_or_default(),
            failed: answer.is_none(),
        }
    }

    /// The record as the answer shows it; `is_whole` adds its source and what each part cost.
    pub(super) fn shown(&self, is_whole: bool) -> Value {
        let measured = |metric: Metric| {
            let measured =
                json!({"number": self.cost.of(metric), "count": 1, "aggregationType": "NONE"});
            (metric.name(), measured)
        };
        let measurements: BTreeMap<&str, Value> = Metric::ALL.into_iter().map(measured).collect();
        let labels: BTreeMap<&str, &str> = self
            .who
            .label
            .iter()
            .map(|label| (crate::opaque_id::HEADER, label.as_str()))
            .collect();
        let mut shown = json!({
            "timestamp": self.at,
            "id": self.id,
            "search_type": if self.dfs { "dfs_query_then_fetch" } else { "query_then_fetch" },
            "failed": self.failed,
            "group_by": "NONE",
            "indices": self.indices,
            "wlm_group_id": self.who.group,
            "labels": labels,
            "total_shards": self.shards,
            "node_id": self.who.node,
            "source_truncated": self.is_truncated,
            "measurements": measurements,
        });
        if let Some((name, roles, backend_roles)) = &self.who.user {
            shown["username"] = json!(name);
            for (key, roles) in [("user_roles", roles), ("backend_roles", backend_roles)] {
                if !roles.is_empty() {
                    shown[key] = json!(roles);
                }
            }
        }
        if is_whole {
            shown["source"] = json!(self.source);
            // A shard finds its hits and shows them in one step (ADR 0358).
            shown["phase_latency_map"] =
                json!({"query": self.cost.latency, "fetch": 0, "expand": 0});
            shown["task_resource_usages"] = self.cost.usages.iter().map(part).collect();
        }
        shown
    }
}

fn part(usage: &Usage) -> Value {
    json!({
        "action": "indices:data/read/search[phase/query]",
        "taskId": usage.number,
        "parentTaskId": -1,
        "nodeId": usage.node,
        "taskResourceUsage": {"cpu_time_in_nanos": usage.nanos, "memory_in_bytes": usage.bytes},
    })
}

#[cfg(test)]
mod tests;
