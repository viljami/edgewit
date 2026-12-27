//! How far a transform is, as `_explain` shows it, and what starting, stopping and running make of that.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Init,
    Started,
    Stopped,
    Finished,
    Failed,
}

/// What the runs did, all together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub pages_processed: u64,
    pub documents_processed: u64,
    pub documents_indexed: u64,
    pub index_time_in_millis: u64,
    pub search_time_in_millis: u64,
}

/// How far each index is, by its name.
pub type Checkpoints = BTreeMap<String, Checkpoint>;

/// The last `_seq_no` of each shard of an index: what comes after it is new.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// Tells an index from a later one with its name, which counts from the start again.
    pub uuid: String,
    pub shards: Vec<Option<i64>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Set by the first run.
    pub metadata_id: Option<String>,
    pub status: Status,
    pub failure_reason: Option<String>,
    pub last_updated_at: i64,
    pub stats: Stats,
    /// The last bucket written, while a run over the whole source goes on.
    pub after_key: Option<Value>,
    /// What a continuous transform has written the buckets of.
    pub done: Option<Checkpoints>,
    /// What it will have when the run that `after_key` belongs to ends, and when that run began.
    pub until: Option<(Checkpoints, i64)>,
    /// When the documents were counted that the last run covered.
    pub last_timestamp: Option<i64>,
}

impl State {
    /// After `_start`. One that finished goes over the whole source again, one that was stopped goes on.
    pub fn start(&mut self, now: i64) {
        if self.metadata_id.is_some() && !matches!(self.status, Status::Init | Status::Started) {
            self.status = Status::Started;
            self.failure_reason = None;
            self.last_updated_at = now;
        }
    }

    /// After `_stop`.
    pub fn stop(&mut self, now: i64) {
        if self.metadata_id.is_some() {
            if !matches!(self.status, Status::Finished | Status::Failed) {
                self.status = Status::Stopped;
            }
            self.last_updated_at = now;
        }
    }

    /// The run failed for `reason`.
    pub fn fail(&mut self, reason: String, now: i64) {
        self.status = Status::Failed;
        self.failure_reason = Some(reason);
        self.last_updated_at = now;
    }

    /// The run came to its end.
    pub fn finish(&mut self, now: i64) {
        self.after_key = None;
        self.last_updated_at = now;
        self.status = Status::Finished;
        if let Some((covered, at)) = self.until.take() {
            self.done = Some(covered);
            self.last_timestamp = Some(at);
            self.status = Status::Started;
        }
    }

    /// The entry of the transform `id` in `_explain`. `newest` is how far the source is now, for one that is continuous.
    #[must_use]
    pub fn explain(&self, id: &str, newest: Option<&Checkpoints>) -> Value {
        let Some(metadata_id) = &self.metadata_id else {
            return json!({"metadata_id": null, "transform_metadata": null});
        };
        let mut metadata = json!({
            "transform_id": id,
            "last_updated_at": self.last_updated_at,
            "status": self.status,
            "failure_reason": self.failure_reason,
            "stats": self.stats,
        });
        if let Some(after) = &self.after_key {
            metadata["after_key"] = after.clone();
        }
        if let Some(newest) = newest {
            let mut stats = json!({});
            if let Some(at) = self.last_timestamp {
                stats["last_timestamp"] = json!(at);
            }
            if self.status != Status::Failed {
                stats["documents_behind"] = json!(behind(self.done.as_ref(), newest));
            }
            metadata["continuous_stats"] = stats;
        }
        json!({"metadata_id": metadata_id, "transform_metadata": metadata})
    }
}

/// The last `_seq_no` of `done` in the shard `number` of the index `name`, if it is still the index `newest` is about.
fn last(done: &Checkpoints, name: &str, newest: &Checkpoint, number: usize) -> Option<i64> {
    let done = done.get(name).filter(|done| done.uuid == newest.uuid)?;
    done.shards.get(number).copied().flatten()
}

/// How many operations of each index come after `done`.
fn behind(done: Option<&Checkpoints>, newest: &Checkpoints) -> BTreeMap<String, i64> {
    let of_index = |(name, newest): (&String, &Checkpoint)| {
        let of_shard = |(number, found): (usize, &Option<i64>)| {
            let done = done.and_then(|done| last(done, name, newest, number));
            (found.unwrap_or(0) - done.unwrap_or(0)).max(0)
        };
        let sum = newest.shards.iter().enumerate().map(of_shard).sum();
        (name.clone(), sum)
    };
    newest.iter().map(of_index).collect()
}

/// The new operations of a shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct News<'a> {
    pub index: &'a str,
    pub shard: usize,
    /// The `_seq_no` that they come after.
    pub after: Option<i64>,
    /// The last one.
    pub until: i64,
}

/// The shards with something new since `done`.
#[must_use]
pub fn news<'a>(done: &Checkpoints, newest: &'a Checkpoints) -> Vec<News<'a>> {
    let of_index = |(index, newest): (&'a String, &'a Checkpoint)| {
        let shards = newest.shards.iter().enumerate();
        shards.filter_map(move |(shard, until)| {
            let after = last(done, index, newest, shard);
            let until = until.filter(|until| Some(*until) > after)?;
            Some(News {
                index,
                shard,
                after,
                until,
            })
        })
    };
    newest.iter().flat_map(of_index).collect()
}

#[cfg(test)]
mod tests;
