//! The monitors, kept in `<data_dir>/_alerting/monitors.json` (ADR 0195), replaced atomically on every change and
//! published to the cluster. Each has the user it searches as, so only this process's user may read the directory.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, PoisonError},
};

use edgewit_alerting::{Refusal, workflow::Workflow};
use edgewit_core::atomic_file;
use edgewit_security::user::User;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::PATH;
use crate::{
    cluster::route::changing_state, error::OpenSearchError, indices::blocking, state::AppState,
};

/// The file, below `data_dir`.
pub const FILE: &str = "_alerting/monitors.json";

/// The most bytes that all monitors have together: the job reads them every second.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// All monitors by their ids.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Monitors {
    /// The number of the next change.
    pub next: u64,
    pub monitors: BTreeMap<String, Stored>,
    /// The workflows by their ids (ADR 0354).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workflows: BTreeMap<String, Stored>,
    /// The detectors of security analytics by their ids (ADR 0423): monitors that hold documents against rules.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub detectors: BTreeMap<String, Stored>,
    /// Those rules by their ids.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rules: BTreeMap<String, StoredRule>,
    /// The rules that say which findings belong together, by their ids (ADR 0424).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub correlations: BTreeMap<String, Stored>,
}

impl Monitors {
    /// The workflows that run the monitor `id`, with their ids.
    pub fn workflows_with(&self, id: &str) -> impl Iterator<Item = (&String, Workflow)> {
        let workflows = self.workflows.iter();
        let read =
            workflows.filter_map(|(of, stored)| Some((of, Workflow::read(&stored.monitor).ok()?)));
        read.filter(move |(_, workflow)| workflow.runs(id))
    }
}

/// A Sigma rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRule {
    pub version: u64,
    pub seq_no: u64,
    pub log_type: String,
    /// The YAML that somebody wrote.
    pub text: String,
}

/// A monitor, a workflow, a detector or a correlation rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub version: u64,
    pub seq_no: u64,
    /// As the API shows it.
    pub monitor: Value,
    /// Who wrote it, when security is on: it searches with the roles of this user.
    pub user: Option<User>,
    /// The backend roles it is shared with (ADR 0451), where those are not the ones of `user`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owners: Option<Vec<String>>,
}

impl Stored {
    /// The backend roles it is shared with. None when it was written while security was off.
    pub fn owners(&self) -> Option<&[String]> {
        let of_user = || self.user.as_ref().map(|user| &user.backend_roles);
        self.owners.as_ref().or_else(of_user).map(Vec::as_slice)
    }
}

/// The stored monitors; none without a file.
///
/// # Errors
///
/// The file cannot be read, or holds something else.
pub fn load(data_dir: &Path) -> io::Result<Monitors> {
    match atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Monitors::default()),
        Err(err) => Err(err),
    }
}

/// Stores `monitors`.
///
/// # Errors
///
/// Any I/O failure.
pub fn save(data_dir: &Path, monitors: &Monitors) -> io::Result<()> {
    write(data_dir, &bytes_of(monitors)?)
}

fn bytes_of(monitors: &Monitors) -> io::Result<Vec<u8>> {
    serde_json::to_vec(monitors).map_err(io::Error::other)
}

fn write(data_dir: &Path, bytes: &[u8]) -> io::Result<()> {
    let (dir, file) = FILE.split_once('/').unwrap_or(("", FILE));
    crate::security::store::write_private(&data_dir.join(dir), file, bytes)
}

/// The stored monitors, read where that may block.
///
/// # Errors
///
/// Those of [`load`].
pub async fn read(state: &AppState) -> Result<Monitors, OpenSearchError> {
    let node = Arc::clone(&state.node);
    blocking(move || Ok(load(&node.data_dir)?)).await
}

/// Applies `edit` to the monitors, stores them, publishes them to the cluster, and answers what `edit` does. The request
/// must not hold the metadata lock: what it did before, such as noting where a new monitor starts, needs it too.
///
/// # Errors
///
/// Those of `edit`, and a 400 when the monitors get too large.
pub async fn change<T: Send + 'static, E>(
    state: &AppState,
    edit: impl FnOnce(&mut Monitors) -> Result<T, E> + Send + 'static,
) -> Result<T, OpenSearchError>
where
    OpenSearchError: From<E>,
{
    let node = Arc::clone(&state.node);
    let changed = blocking(move || {
        let file = node.alerting.file.lock();
        let _file = file.unwrap_or_else(PoisonError::into_inner);
        let mut monitors = load(&node.data_dir)?;
        let before = bytes_of(&monitors)?.len();
        let answer = match edit(&mut monitors) {
            Ok(answer) => answer,
            Err(refusal) => return Ok(Err(OpenSearchError::from(refusal))),
        };
        let bytes = bytes_of(&monitors)?;
        if bytes.len() > MAX_BYTES.max(before) {
            let reason = format!("All monitors together would have more than {MAX_BYTES} bytes");
            return Ok(Err(Refusal::bad(reason).into()));
        }
        write(&node.data_dir, &bytes)?;
        Ok(Ok(answer))
    });
    Box::pin(changing_state(state, PATH, async { changed.await? })).await
}

#[cfg(test)]
mod tests;
