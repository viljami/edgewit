//! What cross-cluster replication did (ADR 0090), counted in memory as the plugin counts it: on the cluster manager
//! for each follower index it replays, and on each leader node for each leader index it answered. A restart, or a new
//! manager, counts from zero.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::store::{Followers, Status};

/// One follower index's replay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Follow {
    /// Changes read from the leader.
    pub read: u64,
    /// Changes written to the follower.
    pub written: u64,
    pub failed_reads: u64,
    pub failed_writes: u64,
    pub write_millis: u64,
}

/// What one leader index served.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lead {
    /// Changes sent.
    pub read: u64,
    /// The bytes of their sources.
    pub bytes: u64,
    pub millis: u64,
}

impl Lead {
    fn add(&mut self, other: Self) {
        self.read += other.read;
        self.bytes += other.bytes;
        self.millis += other.millis;
    }
}

/// The counts, by index.
#[derive(Debug, Default)]
pub struct Stats {
    follow: Mutex<BTreeMap<String, Follow>>,
    lead: Mutex<BTreeMap<String, Lead>>,
}

impl Stats {
    /// Changes follower `index`'s counts.
    pub fn follow(&self, index: &str, change: impl FnOnce(&mut Follow)) {
        let mut all = self.follow.lock().unwrap_or_else(PoisonError::into_inner);
        change(all.entry(index.to_owned()).or_default());
    }

    /// Adds `lead` to leader `index`'s counts.
    pub fn lead(&self, index: &str, lead: Lead) {
        let mut all = self.lead.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(index.to_owned()).or_default().add(lead);
    }

    /// The followers' counts.
    #[must_use]
    pub fn followers(&self) -> BTreeMap<String, Follow> {
        self.follow
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Forgets the followers' counts, once this node is no longer the manager.
    pub fn forget_followers(&self) {
        self.follow
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// This node's leader counts.
    #[must_use]
    pub fn leaders(&self) -> BTreeMap<String, Lead> {
        self.lead
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The `follower_stats` answer: the followers by state, then the counts of the syncing ones, summed and by index.
/// `shards` gives a follower's shard count.
#[must_use]
pub fn follower_stats(
    followers: &Followers,
    counts: &BTreeMap<String, Follow>,
    shards: impl Fn(&str) -> u32,
) -> Value {
    let count = |status: Status| {
        followers
            .values()
            .filter(|follower| follower.status == status)
            .count()
    };
    let (syncing, bootstrapping) = (count(Status::Syncing), count(Status::Bootstrapping));
    let mut index_stats = Map::new();
    let mut total = [0_i64; 7];
    let mut shard_tasks = 0;
    for (name, follower) in followers {
        if follower.status != Status::Syncing {
            continue;
        }
        let shards = shards(name);
        shard_tasks += shards;
        let of = counts.get(name).copied().unwrap_or_default();
        let row = [
            of.written,
            of.read,
            of.failed_reads,
            of.failed_writes,
            of.write_millis,
        ]
        .map(|n| i64::try_from(n).unwrap_or(i64::MAX));
        let checkpoints = [
            follower.follower_checkpoint(shards),
            follower.leader_checkpoint(shards),
        ];
        for (sum, n) in total.iter_mut().zip(row.iter().chain(&checkpoints)) {
            *sum += n;
        }
        index_stats.insert(name.clone(), follow_fields(row, checkpoints));
    }
    let mut body = json!({
        "num_syncing_indices": syncing,
        "num_bootstrapping_indices": bootstrapping,
        "num_paused_indices": count(Status::Paused),
        "num_failed_indices": 0,
        "num_shard_tasks": shard_tasks,
        "num_index_tasks": syncing + bootstrapping,
    });
    let fields = follow_fields(
        [total[0], total[1], total[2], total[3], total[4]],
        [total[5], total[6]],
    );
    if let (Value::Object(body), Value::Object(fields)) = (&mut body, fields) {
        body.extend(fields);
        body.insert("index_stats".to_owned(), Value::Object(index_stats));
    }
    body
}

/// The plugin's fields of a follower's counts: written, read, failed reads, failed writes and write time, then the
/// follower and leader checkpoints.
fn follow_fields(row: [i64; 5], checkpoints: [i64; 2]) -> Value {
    json!({
        "operations_written": row[0],
        "operations_read": row[1],
        "failed_read_requests": row[2],
        "throttled_read_requests": 0,
        "failed_write_requests": row[3],
        "throttled_write_requests": 0,
        "follower_checkpoint": checkpoints[0],
        "leader_checkpoint": checkpoints[1],
        "total_write_time_millis": row[4],
    })
}

/// Adds the leader counts `from` to `into`.
pub fn merge(into: &mut BTreeMap<String, Lead>, from: BTreeMap<String, Lead>) {
    for (name, lead) in from {
        into.entry(name).or_default().add(lead);
    }
}

/// The `leader_stats` answer: the counts of every leader index, summed and by index. Edgewit reads changes from its
/// indices, never from a translog, so the translog counts are 0.
#[must_use]
pub fn leader_stats(leaders: &BTreeMap<String, Lead>) -> Value {
    let mut total = Lead::default();
    let mut index_stats = Map::new();
    for (name, lead) in leaders {
        total.add(*lead);
        index_stats.insert(name.clone(), lead_fields(*lead));
    }
    let mut body = json!({"num_replicated_indices": leaders.len()});
    if let (Value::Object(body), Value::Object(fields)) = (&mut body, lead_fields(total)) {
        body.extend(fields);
        body.insert("index_stats".to_owned(), Value::Object(index_stats));
    }
    body
}

fn lead_fields(lead: Lead) -> Value {
    json!({
        "operations_read": lead.read,
        "translog_size_bytes": 0,
        "operations_read_lucene": lead.read,
        "operations_read_translog": 0,
        "total_read_time_lucene_millis": lead.millis,
        "total_read_time_translog_millis": 0,
        "bytes_read": lead.bytes,
    })
}

#[cfg(test)]
mod tests;
