//! Deployments (ADR 0405): which nodes give their primaries away because they are about to be replaced. Kept in
//! `<data_dir>/deployments.json`, which the cluster manager publishes; the allocation of `edgewit-cluster` carries it out.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use axum::http::Method;
use edgewit_cluster::state::drain::Drains;
use edgewit_core::{error::IndexError, sql::rows::hash_order};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, state::AppState};

pub mod api;

/// The file under `data_dir` that keeps the deployments.
pub const FILE: &str = "deployments.json";

/// The `node.attr.*` values of the nodes that a deployment is about.
type Attributes = BTreeMap<String, String>;

/// The deployments under way, by id, and what each drains.
type Deployments = BTreeMap<String, Attributes>;

/// The deployments this node knows of.
#[derive(Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    deployments: Mutex<Deployments>,
}

fn read(dir: &Path) -> io::Result<Deployments> {
    match edgewit_core::atomic_file::read(&dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Deployments::default()),
        Err(err) => Err(err),
    }
}

impl Store {
    /// The deployments kept in `dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(dir: &Path) -> io::Result<Self> {
        Ok(Self {
            dir: Some(dir.to_owned()),
            deployments: Mutex::new(read(dir)?),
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

    fn lock(&self) -> MutexGuard<'_, Deployments> {
        self.deployments
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What allocation keeps primaries off.
    #[must_use]
    pub fn drains(&self) -> Drains {
        Drains(self.lock().values().cloned().collect())
    }

    /// The deployments as OpenSearch shows them: all, or the one that `id` names.
    #[must_use]
    pub fn shown(&self, id: Option<&str>) -> Value {
        let deployments = self.lock();
        let wanted = deployments
            .iter()
            .filter(|(name, _)| id.is_none_or(|id| id == *name));
        wanted
            .map(|(name, attributes)| {
                let shown = json!({"state": "DRAIN", "attributes": attributes});
                (name.clone(), shown)
            })
            .collect()
    }

    /// Starts deployment `id`, which drains the nodes with `attributes`. Starting it again changes nothing.
    ///
    /// # Errors
    ///
    /// OpenSearch's refusals of an id or attributes, or the file cannot be written.
    fn start(&self, id: &str, attributes: Attributes) -> Result<(), IndexError> {
        check(id, &attributes).map_err(IndexError::illegal_argument)?;
        let mut deployments = self.lock();
        fits(&deployments, id, &attributes).map_err(IndexError::illegal_argument)?;
        let mut next = deployments.clone();
        next.insert(id.to_owned(), attributes);
        self.keep(&mut deployments, next)
    }

    /// Ends deployment `id`, if it is under way.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    fn finish(&self, id: &str) -> Result<(), IndexError> {
        let mut deployments = self.lock();
        let mut next = deployments.clone();
        if next.remove(id).is_none() {
            return Ok(());
        }
        self.keep(&mut deployments, next)
    }

    fn keep(&self, current: &mut Deployments, next: Deployments) -> Result<(), IndexError> {
        if let Some(dir) = &self.dir {
            let bytes = serde_json::to_vec_pretty(&next).map_err(io::Error::other)?;
            edgewit_core::atomic_file::write(dir, FILE, &bytes)?;
        }
        *current = next;
        Ok(())
    }
}

/// OpenSearch's refusal of an id or of attributes, whatever else is under way.
fn check(id: &str, attributes: &Attributes) -> Result<(), String> {
    if id.starts_with('_') {
        return Err("deployment ID must not start with '_'".to_owned());
    }
    if id.contains(char::is_whitespace) {
        return Err("deployment ID must not contain whitespace".to_owned());
    }
    for (name, value) in attributes {
        if value.is_empty() {
            return Err(format!(
                "attribute value for key [{name}] must not be empty"
            ));
        }
        if value.contains('*') {
            return Err(format!("attribute value [{value}] must not contain '*'"));
        }
    }
    Ok(())
}

/// OpenSearch's refusal of a deployment that does not go together with those under way: all name the same attributes, and no
/// two the same value of one.
fn fits(deployments: &Deployments, id: &str, attributes: &Attributes) -> Result<(), String> {
    for current in deployments.values() {
        if !current.keys().eq(attributes.keys()) {
            return Err(format!(
                "deployment attribute keys [{}] must match existing deployment keys [{}]",
                names(attributes).join(", "),
                names(current).join(", ")
            ));
        }
    }
    for (name, current) in deployments {
        if name == id {
            if current != attributes {
                return Err(format!(
                    "deployment [{id}] is not allowed to update targeting attributes to {}, already targeted {}",
                    pairs(attributes),
                    pairs(current)
                ));
            }
            continue;
        }
        let taken = current
            .iter()
            .find(|(key, value)| attributes.get(*key) == Some(*value));
        if let Some((key, value)) = taken {
            return Err(format!(
                "deployment [{name}] already targets attribute {key}={value}"
            ));
        }
    }
    Ok(())
}

/// The names of `attributes`, in the order of a Java `HashMap`.
fn names(attributes: &Attributes) -> Vec<String> {
    hash_order(attributes.keys().cloned().collect())
}

/// `attributes` as Java prints a map.
fn pairs(attributes: &Attributes) -> String {
    let pairs: Vec<String> = names(attributes)
        .into_iter()
        .map(|name| format!("{name}={}", attributes[&name]))
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// The routes of deployments.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(api::all)))
        .routes(documented(&[Method::GET], routes!(api::one)))
        .routes(documented(&[Method::POST], routes!(api::change)))
}

#[cfg(test)]
mod tests;
