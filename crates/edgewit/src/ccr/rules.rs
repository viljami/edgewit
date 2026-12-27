//! The auto-follow rules of this cluster (ADR 0089), kept in `<data_dir>/autofollow.json`, replaced atomically on
//! every change and published to the cluster like `replication.json`. Each rule names a remote cluster and a pattern
//! of its indices: the cluster manager starts a follower for each leader index the pattern matches.

use std::{io, path::Path};

use serde::{Deserialize, Serialize};

use super::settings::Own;
use crate::cluster::ccs::RemoteUser;

pub const FILE: &str = "autofollow.json";

/// What the follower of a leader index is named after, in `follower_index_pattern`.
pub const LEADER_INDEX: &str = "{{leader_index}}";

/// One auto-follow rule, named `name` within its remote cluster `leader_alias`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub leader_alias: String,
    pub name: String,
    /// The leader indices to follow: a name, a pattern with `*` or a comma list of them.
    pub pattern: String,
    /// The follower's name, with [`LEADER_INDEX`] for the leader's; the leader's name when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follower_index_pattern: Option<String>,
    /// The user who added the rule, whom the leader checks for every follower it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<RemoteUser>,
    /// The settings its followers have beside their leader's (ADR 0406).
    #[serde(default, skip_serializing_if = "Own::is_empty")]
    pub settings: Own,
}

impl Rule {
    /// The follower index of `leader_index`.
    #[must_use]
    pub fn follower(&self, leader_index: &str) -> String {
        self.follower_index_pattern.as_ref().map_or_else(
            || leader_index.to_owned(),
            |pattern| pattern.replace(LEADER_INDEX, leader_index),
        )
    }
}

/// The rules `data_dir` holds; none without the file.
///
/// # Errors
///
/// The file exists but cannot be read or parsed.
pub fn load(data_dir: &Path) -> io::Result<Vec<Rule>> {
    match edgewit_core::atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

/// Replaces the file with `rules`.
///
/// # Errors
///
/// The file cannot be written.
pub fn save(data_dir: &Path, rules: &[Rule]) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(rules).map_err(io::Error::other)?;
    edgewit_core::atomic_file::write(data_dir, FILE, &bytes)
}

#[cfg(test)]
mod tests;
