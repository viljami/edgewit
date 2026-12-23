//! The monitors, kept in `<data_dir>/_alerting/monitors.json` (ADR 0195), replaced atomically on every change and
//! published to the cluster. Each has the user it searches as, so only this process's user may read the directory.

use std::{collections::BTreeMap, io, path::Path};

use edgewit_core::atomic_file;
use edgewit_security::user::User;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The file, below `data_dir`.
pub const FILE: &str = "_alerting/monitors.json";

/// All monitors by their ids.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Monitors {
    /// The number of the next change.
    pub next: u64,
    pub monitors: BTreeMap<String, Stored>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub version: u64,
    pub seq_no: u64,
    /// As the API shows it.
    pub monitor: Value,
    /// Who wrote it, when security is on: it searches with the roles of this user.
    pub user: Option<User>,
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
    let bytes = serde_json::to_vec(monitors).map_err(io::Error::other)?;
    let (dir, file) = FILE.split_once('/').unwrap_or(("", FILE));
    crate::security::store::write_private(&data_dir.join(dir), file, &bytes)
}

#[cfg(test)]
mod tests;
