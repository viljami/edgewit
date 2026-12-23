//! Taking a zone out of service (ADR 0212): its nodes stop voting, have time to finish their searches, and are then no
//! longer counted among the nodes of the cluster until the zone is brought back. Kept in
//! `<data_dir>/decommission.json`, which the cluster manager publishes; `cluster::decommission` carries it out.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-decommission/>

use std::{
    collections::BTreeMap,
    fmt, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use axum::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, state::AppState};

pub mod api;

/// The file under `data_dir` that keeps what is out of service.
pub const FILE: &str = "decommission.json";

/// How far taking a zone out has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Its nodes are about to stop voting.
    Init,
    /// Its nodes finish what they were asked.
    Draining,
    /// Its nodes are out.
    Successful,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Init => "INIT",
            Self::Draining => "DRAINING",
            Self::Successful => "SUCCESSFUL",
        })
    }
}

/// A value of an awareness attribute that is out of service, or on its way there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decommission {
    pub attribute: String,
    pub value: String,
    pub status: Status,
    /// Names the request that started it.
    pub request: String,
    /// How long its nodes drain, in milliseconds.
    pub delay_ms: u64,
    /// When they have drained, on the manager's clock in milliseconds since the Unix epoch; 0 before they drain.
    pub until: u64,
}

/// The attribute and its value, as OpenSearch's messages name them.
impl fmt::Display for Decommission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            attribute, value, ..
        } = self;
        write!(
            f,
            "DecommissionAttribute{{attributeName='{attribute}', attributeValue='{value}'}}"
        )
    }
}

impl Decommission {
    /// Whether a node with `attributes` is to go.
    #[must_use]
    pub fn covers(&self, attributes: &BTreeMap<String, String>) -> bool {
        attributes.get(&self.attribute) == Some(&self.value)
    }

    /// Whether a node with `attributes` is out.
    #[must_use]
    pub fn cuts(&self, attributes: &BTreeMap<String, String>) -> bool {
        self.status == Status::Successful && self.covers(attributes)
    }

    /// What follows at `now`, once the nodes to go no longer vote; `None` while there is nothing to do.
    #[must_use]
    pub fn next(&self, now: u64) -> Option<Self> {
        match self.status {
            Status::Init => Some(Self {
                status: Status::Draining,
                until: now.saturating_add(self.delay_ms),
                ..self.clone()
            }),
            Status::Draining if now >= self.until => Some(Self {
                status: Status::Successful,
                ..self.clone()
            }),
            _ => None,
        }
    }

    /// `metadata.decommissionedAttribute` of `_cluster/state`.
    #[must_use]
    pub fn shown(&self) -> Value {
        json!({
            "awareness": {&self.attribute: &self.value},
            "status": self.status,
            "requestID": self.request,
        })
    }
}

/// What the file holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current: Option<Decommission>,
}

/// What this node knows to be out of service.
#[derive(Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    current: Mutex<Option<Decommission>>,
}

fn read(dir: &Path) -> io::Result<Option<Decommission>> {
    match edgewit_core::atomic_file::read(&dir.join(FILE)) {
        Ok(bytes) => {
            let kept: Kept = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            Ok(kept.current)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

impl Store {
    /// What the file in `dir` holds.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(dir: &Path) -> io::Result<Self> {
        Ok(Self {
            dir: Some(dir.to_owned()),
            current: Mutex::new(read(dir)?),
        })
    }

    /// Reads the file again, after the cluster manager published a new one.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn reload(&self) -> io::Result<()> {
        if let Some(dir) = &self.dir {
            *self.lock() = read(dir)?;
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Option<Decommission>> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn get(&self) -> Option<Decommission> {
        self.lock().clone()
    }

    /// Replaces what is out of service.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn set(&self, next: Option<Decommission>) -> io::Result<()> {
        let mut current = self.lock();
        let kept = Kept { current: next };
        if let Some(dir) = &self.dir {
            let bytes = serde_json::to_vec_pretty(&kept).map_err(io::Error::other)?;
            edgewit_core::atomic_file::write(dir, FILE, &bytes)?;
        }
        *current = kept.current;
        Ok(())
    }
}

/// The routes of taking a zone out and back.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::PUT], routes!(api::put)))
        .routes(documented(&[Method::GET], routes!(api::status)))
        .routes(documented(&[Method::DELETE], routes!(api::delete)))
}

#[cfg(test)]
mod tests;
