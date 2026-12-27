//! The follower indices of this cluster and where each is (ADR 0087), kept in `<data_dir>/replication.json`, replaced
//! atomically on every change and published to the cluster like `sm.json`. Every change happens on the cluster
//! manager under the metadata lock; other nodes read the copy the last publication left.

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};

use super::settings::Own;
use crate::cluster::ccs::RemoteUser;

pub const FILE: &str = "replication.json";

/// The reason a replication was started, paused or resumed by a user, as the plugin words it.
pub const USER_INITIATED: &str = "User initiated";

/// Where a follower index is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    /// Copying the leader until it first catches up.
    Bootstrapping,
    /// Replaying the leader's changes as they come.
    Syncing,
    /// Stopped by `_pause` or by a failure the replication cannot get past, until `_resume`.
    Paused,
}

/// One follower index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follower {
    pub leader_alias: String,
    pub leader_index: String,
    pub status: Status,
    pub reason: String,
    /// The leader's change feed cursor after the last replayed change; `None` before the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// The leader's shards' next visible `_seq_no`s, summed, at the last read.
    #[serde(default)]
    pub leader_visible: u64,
    /// The user who started the replication, whom the leader checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<RemoteUser>,
    /// Counts the changes by the API, so a replay that read before one does not overwrite it.
    #[serde(default)]
    pub generation: u64,
    /// The settings it has beside its leader's (ADR 0406).
    #[serde(default, skip_serializing_if = "Own::is_empty")]
    pub settings: Own,
}

impl Follower {
    /// The `_seq_no` of the last change replayed from each shard, summed, as OpenSearch's checkpoints count: `-1`
    /// per shard before any.
    #[must_use]
    pub fn follower_checkpoint(&self, shards: u32) -> i64 {
        checkpoint(next_of(self.cursor.as_deref().unwrap_or_default()), shards)
    }

    /// The leader's checkpoint, counted as [`Follower::follower_checkpoint`].
    #[must_use]
    pub fn leader_checkpoint(&self, shards: u32) -> i64 {
        checkpoint(self.leader_visible, shards)
    }
}

/// The next `_seq_no` of each shard in `cursor`, summed.
#[must_use]
pub fn next_of(cursor: &str) -> u64 {
    let entries = cursor.split(',');
    let numbers = entries.filter_map(|entry| entry.split('~').next()?.parse::<u64>().ok());
    numbers.sum()
}

/// The last `_seq_no` of `shards` shards whose next ones sum to `next`, summed.
fn checkpoint(next: u64, shards: u32) -> i64 {
    i64::try_from(next).unwrap_or(i64::MAX) - i64::from(shards)
}

/// The follower indices, by name.
pub type Followers = BTreeMap<String, Follower>;

/// The follower indices `data_dir` holds; none without the file.
///
/// # Errors
///
/// The file exists but cannot be read or parsed.
pub fn load(data_dir: &Path) -> io::Result<Followers> {
    match edgewit_core::atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Followers::new()),
        Err(err) => Err(err),
    }
}

/// Replaces the file with `followers`.
///
/// # Errors
///
/// The file cannot be written.
pub fn save(data_dir: &Path, followers: &Followers) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(followers).map_err(io::Error::other)?;
    edgewit_core::atomic_file::write(data_dir, FILE, &bytes)
}

#[cfg(test)]
mod tests;
