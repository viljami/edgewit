//! The stored pipelines, kept as their bodies in `<data_dir>/ingest_pipelines.json`, replaced atomically (ADR 0005)
//! and published to a cluster with the other metadata files (ADR 0022).

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde_json::{Map, Value, json};

use super::{
    Pipeline, Stores,
    counts::Operation,
    geo::{self, Databases},
    limit,
};
use crate::{
    atomic_file,
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    scripts::Scripts,
};

/// Where the pipelines are kept, under `data_dir`.
pub const FILE: &str = "ingest_pipelines.json";

/// One stored pipeline: its body as given, and parsed.
#[derive(Debug, Clone)]
struct Stored {
    body: Value,
    pipeline: Arc<Pipeline>,
}

/// The stored pipelines.
#[derive(Debug, Default)]
pub struct Pipelines {
    /// `None` keeps them in memory only, for tests.
    dir: Option<PathBuf>,
    map: Mutex<Option<BTreeMap<String, Stored>>>,
    /// Those that were forgotten, for their counts.
    before: Mutex<BTreeMap<String, Arc<Pipeline>>>,
    /// The runs of the pipelines that writes ask for.
    total: Arc<Operation>,
    stores: Stores,
}

impl Pipelines {
    /// The pipelines in `data_dir`, whose `geoip` processors read the databases in its [`geo::DIR`].
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: Some(data_dir.to_owned()),
            map: Mutex::new(None),
            before: Mutex::default(),
            total: Arc::default(),
            stores: Stores {
                databases: Databases::new(&data_dir.join(geo::DIR)),
                ..Stores::default()
            },
        }
    }

    /// The pipelines, with the databases of `geoip` processors in `dir`.
    #[must_use]
    pub fn with_databases(self, dir: &Path) -> Self {
        Self {
            stores: Stores {
                databases: Databases::new(dir),
                ..self.stores
            },
            ..self
        }
    }

    /// Lets the processors run the stored `scripts`.
    pub fn use_scripts(&self, scripts: &Arc<Scripts>) {
        self.stores.scripts.get_or_init(|| Arc::clone(scripts));
    }

    /// Parses `body` as the pipeline `id`, without storing it.
    ///
    /// # Errors
    ///
    /// Those of [`Pipeline::parse`].
    pub fn parse(&self, id: &str, body: &Value) -> Result<Pipeline, IndexError> {
        Pipeline::parse(id, body, &self.stores)
    }

    /// Stores `body` as the pipeline `id`, replacing one of that id.
    ///
    /// # Errors
    ///
    /// Those of [`Pipeline::parse`]; `i_o_exception`.
    pub fn put(&self, id: &str, body: Value) -> Result<(), IndexError> {
        let mut pipeline = self.parse(id, &body)?;
        limit::check(&pipeline)?;
        self.change(|map| {
            if let Some(old) = map.get(id) {
                pipeline.count_on(&old.pipeline);
            }
            let pipeline = Arc::new(pipeline);
            map.insert(id.to_owned(), Stored { body, pipeline });
            Ok(())
        })
    }

    /// The bodies of the pipelines `ids` selects (a comma list of ids and `*` globs; every one when `None`), sorted.
    /// A missing id is left out, as OpenSearch leaves it out.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the pipelines cannot be read.
    pub fn get(&self, ids: Option<&str>) -> Result<Vec<(String, Value)>, IndexError> {
        let mut guard = self.lock();
        let map = self.loaded(&mut guard)?;
        Ok(map
            .iter()
            .filter(|(id, _)| {
                ids.is_none_or(|ids| ids.split(',').any(|part| glob_matches(part, id)))
            })
            .map(|(id, stored)| (id.clone(), stored.body.clone()))
            .collect())
    }

    /// The parsed pipeline `id`.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the pipelines cannot be read.
    pub fn pipeline(&self, id: &str) -> Result<Option<Arc<Pipeline>>, IndexError> {
        let mut guard = self.lock();
        let map = self.loaded(&mut guard)?;
        Ok(map.get(id).map(|stored| Arc::clone(&stored.pipeline)))
    }

    /// Deletes the pipelines `ids` selects (a comma list of ids and `*` globs).
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` when nothing matches; `i_o_exception`.
    pub fn delete(&self, ids: &str) -> Result<(), IndexError> {
        self.change(|map| {
            let before = map.len();
            map.retain(|id, _| !ids.split(',').any(|part| glob_matches(part, id)));
            if map.len() == before {
                return Err(IndexError::of(
                    ErrorKind::ResourceNotFoundException,
                    format!("pipeline [{ids}] is missing"),
                ));
            }
            Ok(())
        })
    }

    /// Forgets the pipelines in memory, so the next use reads the file again (ADR 0022).
    pub fn reload(&self) {
        if self.dir.is_some() {
            let Some(map) = self.lock().take() else {
                return;
            };
            let known = map.into_iter().map(|(id, stored)| (id, stored.pipeline));
            *self.forgotten() = known.collect();
        }
    }

    /// What counts the runs of the pipelines that writes ask for.
    #[must_use]
    pub fn total(&self) -> &Arc<Operation> {
        &self.total
    }

    /// `ingest` of `_nodes/stats`.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the pipelines cannot be read.
    pub fn stats(&self) -> Result<Value, IndexError> {
        let mut guard = self.lock();
        let stored = self.loaded(&mut guard)?.iter();
        let pipelines: Map<String, Value> = stored
            .map(|(id, stored)| (id.clone(), stored.pipeline.stats()))
            .collect();
        Ok(json!({"total": self.total.shown(), "pipelines": pipelines}))
    }

    fn forgotten(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Pipeline>>> {
        self.before.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(
        &self,
        apply: impl FnOnce(&mut BTreeMap<String, Stored>) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let mut guard = self.lock();
        let mut next = self.loaded(&mut guard)?.clone();
        apply(&mut next)?;
        if let Some(dir) = &self.dir {
            let bodies: BTreeMap<&String, &Value> =
                next.iter().map(|(id, stored)| (id, &stored.body)).collect();
            atomic_file::write(
                dir,
                FILE,
                &serde_json::to_vec(&bodies).map_err(io::Error::other)?,
            )?;
        }
        *guard = Some(next);
        Ok(())
    }

    fn loaded<'a>(
        &self,
        guard: &'a mut MutexGuard<'_, Option<BTreeMap<String, Stored>>>,
    ) -> Result<&'a BTreeMap<String, Stored>, IndexError> {
        if guard.is_none() {
            let bodies: BTreeMap<String, Value> = match self
                .dir
                .as_ref()
                .map(|dir| crate::atomic_file::read(&dir.join(FILE)))
            {
                None => BTreeMap::new(),
                Some(Ok(bytes)) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
                Some(Err(err)) if err.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
                Some(Err(err)) => return Err(err.into()),
            };
            let before = std::mem::take(&mut *self.forgotten());
            let mut map = BTreeMap::new();
            for (id, body) in bodies {
                // One that is refused now, such as for a database that is gone, stays: its documents say why they fail.
                let mut pipeline = self.parse(&id, &body).unwrap_or_else(|refused| {
                    tracing::warn!("cannot load ingest pipeline [{id}]: {}", refused.reason);
                    Pipeline::unloaded(&id, &refused)
                });
                if let Some(old) = before.get(&id) {
                    pipeline.count_on(old);
                }
                let pipeline = Arc::new(pipeline);
                map.insert(id, Stored { body, pipeline });
            }
            **guard = Some(map);
        }
        Ok(guard.get_or_insert_with(BTreeMap::new))
    }

    fn lock(&self) -> MutexGuard<'_, Option<BTreeMap<String, Stored>>> {
        self.map.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;
