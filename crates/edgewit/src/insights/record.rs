//! One search among the top ones, and how the answer shows it.

use std::collections::BTreeMap;

use edgewit_core::id;
use edgewit_security::Subject;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Asked, Ended, cost::Usage};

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

    pub(super) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|metric| metric.name() == name)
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

    fn add(&mut self, other: &Self) {
        self.latency = self.latency.saturating_add(other.latency);
        self.cpu = self.cpu.saturating_add(other.cpu);
        self.memory = self.memory.saturating_add(other.memory);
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

    /// Adds the user and their roles to `shown`.
    pub(super) fn show_user(&self, shown: &mut Value) {
        let Some((name, roles, backend_roles)) = &self.user else {
            return;
        };
        shown["username"] = json!(name);
        for (key, roles) in [("user_roles", roles), ("backend_roles", backend_roles)] {
            if !roles.is_empty() {
                shown[key] = json!(roles);
            }
        }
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
    /// The id of its task, and how it ended. Older nodes do not say.
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    status: Option<String>,
    /// The group of the searches like it, if those count together.
    #[serde(default)]
    pub group: Option<String>,
    /// How many searches its cost is the sum of; 0 for a search that counts alone.
    #[serde(default)]
    count: u64,
}

impl Record {
    /// The search `asked` of `who`, its task, its cost and how it ended. The source has up to `longest` characters.
    pub(super) fn new(
        (asked, task): (&Asked, Option<&str>),
        who: Who,
        (cost, ended): (Cost, Ended<'_>),
        longest: usize,
    ) -> Self {
        let mut source = asked.source();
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
            shards: ended
                .answer()
                .and_then(|answer| answer["_shards"]["total"].as_u64())
                .unwrap_or_default(),
            failed: ended.answer().is_none(),
            task: task.map(str::to_owned),
            status: Some(ended.name().to_owned()),
            group: None,
            count: 0,
        }
    }

    /// What it cost, or what a search of its group cost on average.
    pub(super) fn value(&self, metric: Metric) -> u64 {
        self.cost.of(metric) / self.count.max(1)
    }

    /// Makes it the first search of its group, for which the next ones count as well.
    pub(super) const fn lead(&mut self) {
        self.count = 1;
    }

    /// Adds what another search of its group cost.
    pub(super) fn add(&mut self, cost: &Cost) {
        self.cost.add(cost);
        self.count += 1;
    }

    /// Who asked.
    pub(super) const fn who(&self) -> &Who {
        &self.who
    }

    /// The record as the answer shows it; `is_whole` adds its source and what each part cost.
    pub(super) fn shown(&self, is_whole: bool) -> Value {
        let measured = |metric: Metric| {
            let kind = if self.count > 0 { "AVERAGE" } else { "NONE" };
            let count = self.count.max(1);
            let number = self.cost.of(metric);
            let measured = json!({"number": number, "count": count, "aggregationType": kind});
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
            "group_by": if self.count > 0 { "SIMILARITY" } else { "NONE" },
            "indices": self.indices,
            "wlm_group_id": self.who.group,
            "labels": labels,
            "total_shards": self.shards,
            "node_id": self.who.node,
            "source_truncated": self.is_truncated,
            "measurements": measurements,
        });
        if let Some(group) = &self.group {
            shown["query_group_hashcode"] = json!(group);
        }
        self.who.show_user(&mut shown);
        if is_whole {
            shown["source"] = json!(self.source);
            // A shard finds its hits and shows them in one step (ADR 0358).
            shown["phase_latency_map"] =
                json!({"query": self.value(Metric::Latency), "fetch": 0, "expand": 0});
            shown["task_resource_usages"] = self.parts().collect();
        }
        shown
    }

    /// What each part cost.
    fn parts(&self) -> impl Iterator<Item = Value> {
        let number = self.task.as_ref().and_then(|id| id.rsplit(':').next());
        let whole: i64 = number.and_then(|text| text.parse().ok()).unwrap_or(-1);
        self.cost.usages.iter().map(move |usage| part(usage, whole))
    }

    /// The record as one of the searches that ended lately shows it: with the id that it had while it ran.
    pub(super) fn finished(&self) -> Value {
        let mut shown = self.shown(true);
        shown["top_n_id"] = json!(self.id);
        shown["id"] = json!(self.task);
        shown["status"] = json!(self.status);
        if !self.is_truncated {
            shown["source"] = serde_json::from_str(&self.source).unwrap_or_default();
        }
        shown
    }
}

fn part(usage: &Usage, whole: i64) -> Value {
    json!({
        "action": "indices:data/read/search[phase/query]",
        "taskId": usage.number,
        "parentTaskId": whole,
        "nodeId": usage.node,
        "taskResourceUsage": {"cpu_time_in_nanos": usage.nanos, "memory_in_bytes": usage.bytes},
    })
}

#[cfg(test)]
mod tests;
