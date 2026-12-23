//! The forwarding rules and how far each has come (ADR 0129), kept in `<data_dir>/forward.json`, replaced atomically
//! on every change and published to the cluster like `replication.json`.

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cluster::ccs::RemoteUser;

pub const FILE: &str = "forward.json";

/// Stands for the source index's name in a rule's `target_index`.
pub const INDEX: &str = "{index}";

/// What happens to a document the target refuses for good.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnError {
    /// Its index is not forwarded further until `_resume`.
    #[default]
    Stop,
    /// It is counted and left out.
    Skip,
}

/// One rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// The source: a name or a wildcard pattern.
    pub index: String,
    /// The name of a `forward.targets.*`.
    pub target: String,
    pub target_index: String,
    /// The most operations in one `_bulk`.
    pub batch_size: usize,
    pub on_error: OnError,
    #[serde(default)]
    pub paused: bool,
    /// Who wrote the rule, whose permissions it reads with; none without security.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<RemoteUser>,
    /// Counts the changes by the API, so a run that read before one does not overwrite it.
    #[serde(default)]
    pub generation: u64,
    /// The indices it forwards, by name.
    #[serde(default)]
    pub indices: BTreeMap<String, Progress>,
}

impl Rule {
    /// The target's index for the source `index`.
    #[must_use]
    pub fn target_of(&self, index: &str) -> String {
        self.target_index.replace(INDEX, index)
    }
}

/// How far one index has come.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub uuid: String,
    /// The change feed's cursor after the last page that arrived; `None` before the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Each shard's primary term when that page was read.
    #[serde(default)]
    pub terms: Vec<u64>,
    /// The shards' next visible `_seq_no`s, summed, at the last read.
    #[serde(default)]
    pub visible: u64,
    /// The operations the target took.
    #[serde(default)]
    pub sent: u64,
    /// The documents left out with [`OnError::Skip`].
    #[serde(default)]
    pub skipped: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

impl Progress {
    /// How many operations the target is behind, at most: a document written twice counts twice.
    #[must_use]
    pub fn lag(&self) -> u64 {
        let next: u64 = self
            .cursor
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter_map(|entry| entry.split('~').next()?.parse::<u64>().ok())
            .sum();
        self.visible.saturating_sub(next)
    }

    /// Whether it waits for `_resume`.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.state() == State::Stopped
    }

    fn state(&self) -> State {
        self.error
            .as_ref()
            .map_or(State::Running, |error| error.state)
    }
}

/// The last thing that went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// What it left the index in.
    pub state: State,
    #[serde(rename = "type")]
    pub kind: String,
    pub reason: String,
    /// The document the target refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// What a rule, or one of its indices, does. The worst state of a rule's indices is the rule's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    /// Tried again later by itself.
    Retrying,
    /// Waits for `_resume`.
    Stopped,
    Paused,
}

/// The rules, by name.
pub type Rules = BTreeMap<String, Rule>;

/// Rule `name` as the API shows it.
#[must_use]
pub fn render(name: &str, rule: &Rule) -> Value {
    let worst = rule.indices.values().map(Progress::state).max();
    let state = if rule.paused {
        State::Paused
    } else {
        worst.unwrap_or(State::Running)
    };
    let indices: Vec<Value> = rule
        .indices
        .iter()
        .map(|(index, progress)| {
            let mut shown = json!({
                "index": index,
                "target_index": rule.target_of(index),
                "status": progress.state(),
                "lag": progress.lag(),
                "sent": progress.sent,
                "skipped": progress.skipped,
            });
            if let Some(error) = &progress.error {
                shown["error"] = json!({"type": error.kind, "reason": error.reason});
                if let Some(id) = &error.id {
                    shown["error"]["_id"] = json!(id);
                }
            }
            shown
        })
        .collect();
    json!({
        "name": name,
        "index": rule.index,
        "target": rule.target,
        "target_index": rule.target_index,
        "batch_size": rule.batch_size,
        "on_error": rule.on_error,
        "status": state,
        "lag": rule.indices.values().map(Progress::lag).sum::<u64>(),
        "indices": indices,
    })
}

/// The rules `data_dir` holds; none without the file.
///
/// # Errors
///
/// The file exists but cannot be read or parsed.
pub fn load(data_dir: &Path) -> io::Result<Rules> {
    match edgewit_core::atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Rules::new()),
        Err(err) => Err(err),
    }
}

/// Replaces the file with `rules`.
///
/// # Errors
///
/// The file cannot be written.
pub fn save(data_dir: &Path, rules: &Rules) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(rules).map_err(io::Error::other)?;
    edgewit_core::atomic_file::write(data_dir, FILE, &bytes)
}

#[cfg(test)]
mod tests;
